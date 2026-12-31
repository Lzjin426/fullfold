use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use quick_xml::Reader;
use quick_xml::events::Event;
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Filter,
    ImportSource, InlineImage, ItemKind, ItemStatus, Patch, Sort, Fullfold,
};

fn filter() -> Filter {
    Filter::default()
}

fn png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    let pixels: Vec<u8> = color
        .iter()
        .copied()
        .cycle()
        .take((width * height * 4) as usize)
        .collect();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
        .expect("编码 PNG");
    bytes
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn write_source(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn item_dirs(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for year in fs::read_dir(root).unwrap().flatten() {
        if !year.file_type().unwrap().is_dir() {
            continue;
        }
        let name = year.file_name();
        if !name.to_string_lossy().chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        for month in fs::read_dir(year.path()).unwrap().flatten() {
            if !month.file_type().unwrap().is_dir() {
                continue;
            }
            for item in fs::read_dir(month.path()).unwrap().flatten() {
                if item.file_name().to_string_lossy().starts_with("cap_")
                    && item.path().join("item.json").is_file()
                {
                    out.push(item.path());
                }
            }
        }
    }
    out.sort();
    out
}

fn dir_of(root: &Path, id: &str) -> PathBuf {
    item_dirs(root)
        .into_iter()
        .find(|dir| {
            let json: serde_json::Value =
                serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap();
            json["id"] == serde_json::json!(id)
        })
        .unwrap_or_else(|| panic!("找不到条目目录 {id}"))
}

fn read_json(dir: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap()
}

struct HttpServer {
    base: String,
    _handle: JoinHandle<()>,
}

impl HttpServer {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
}

fn spawn_http_server() -> HttpServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let cover = png(24, 18, [220, 30, 30, 255]);
    let inline = png(12, 12, [30, 180, 30, 255]);
    let handle = std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Ok(reader_stream) = stream.try_clone() else {
                continue;
            };
            let mut reader = BufReader::new(reader_stream);
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) if line == "\r\n" || line == "\n" => break,
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            let (status, body, content_type) = match path.as_str() {
                "/cover.png" => ("200 OK", cover.as_slice(), "image/png"),
                "/inline.png" => ("200 OK", inline.as_slice(), "image/png"),
                _ => ("404 Not Found", b"missing".as_slice(), "text/plain"),
            };
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body);
            let _ = stream.flush();
        }
    });
    HttpServer {
        base: format!("http://{addr}"),
        _handle: handle,
    }
}

fn source() -> CaptureSource {
    CaptureSource {
        url: "https://example.com/post".to_string(),
        title: "测试文章".to_string(),
        site: "example.com".to_string(),
        author: Some("作者甲".to_string()),
        published_at: Some("2026-12-03".to_string()),
        excerpt: Some("文章摘要".to_string()),
        private_url: None,
    }
}

fn article_payload(server: &HttpServer) -> CapturePayload {
    let cover = server.url("/cover.png");
    let inline = server.url("/inline.png");
    let missing = server.url("/missing.png");
    let markdown = format!(
        "# 测试文章\n\n独特正文短语在这里。\n\n## 小节\n\n- 列表一\n- 列表二\n\n1. 有序一\n2. 有序二\n\n> 引用内容\n\n**粗体** *斜体* `行内代码` [链接](https://example.com/link)\n\n![封面]({cover})\n![内联]({inline})\n![缺失]({missing})\n"
    );
    let html = format!(
        "<html><body><h1>测试文章</h1><p>独特正文短语<script>alert(1)</script></p><iframe src=\"https://evil\"></iframe><form><input></form><p class=\"intro\" style=\"color:red\" onclick=\"x()\">段落</p><img src=\"{cover}\" onerror=\"alert(1)\"><img src=\"{inline}\" class=\"pic\"><img src=\"{missing}\"></body></html>"
    );
    CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: source(),
        images: vec![
            CaptureImage {
                url: cover,
                alt: "封面".to_string(),
                caption: String::new(),
                width: 0,
                height: 0,
                role: "cover".to_string(),
                data_base64: None,
                author: None,
                source_url: None,
                exif: None,
                ..Default::default()
            },
            CaptureImage {
                url: inline.clone(),
                alt: "内联".to_string(),
                caption: String::new(),
                width: 0,
                height: 0,
                role: "inline".to_string(),
                data_base64: None,
                author: None,
                source_url: None,
                exif: None,
                ..Default::default()
            },
            CaptureImage {
                url: missing,
                alt: "缺失".to_string(),
                caption: String::new(),
                width: 0,
                height: 0,
                role: "inline".to_string(),
                data_base64: None,
                author: None,
                source_url: None,
                exif: None,
                ..Default::default()
            },
        ],
        article: Some(CaptureArticle {
            markdown,
            html,
            text: String::new(),
            reading_min: 6,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    }
}

#[test]
fn article_capture_cleans_searches_and_exports_quiet() {
    let server = spawn_http_server();
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let payload = article_payload(&server);

    let mut progress = Vec::new();
    let report = backend
        .save_capture(&payload, &mut |p| progress.push((p.done, p.total)))
        .unwrap();
    assert_eq!(report.accepted, 1);
    assert_eq!(report.duplicates, 0);
    assert_eq!(report.items.len(), 1);
    assert_eq!(progress, vec![(1, 1)]);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].0, server.url("/missing.png"));
    assert_eq!(report.failed[0].1, "http_404");

    let id = report.items[0].clone();
    let item = backend.item(&id).unwrap();
    assert_eq!(item.kind, ItemKind::Article);
    assert_eq!(item.status, ItemStatus::Inbox);
    assert_eq!(item.source_url.as_deref(), Some("https://example.com/post"));
    assert_eq!(item.author.as_deref(), Some("作者甲"));
    assert_eq!(item.published_at.as_deref(), Some("2026-12-03"));
    assert_eq!(item.excerpt.as_deref(), Some("文章摘要"));
    assert_eq!(item.reading_min, 6);
    let cover_rel = format!(
        "files/inline/{}.png",
        &sha256_hex(&png(24, 18, [220, 30, 30, 255]))[..8]
    );
    assert_eq!(item.cover.as_deref(), Some(cover_rel.as_str()));

    let counts = backend.counts().unwrap();
    assert_eq!((counts.all, counts.inbox), (1, 1));

    let dir = dir_of(&library, &id);
    assert!(dir.join("files/content.md").is_file());
    assert!(dir.join("files/snapshot.html").is_file());
    assert!(dir.join(item.cover.as_deref().unwrap()).is_file());
    assert_eq!(
        backend.original_path(&id).unwrap(),
        dir.join(item.cover.as_deref().unwrap())
    );
    assert!(backend.thumbnail(&id, 512).unwrap().is_file());
    let cover_path = dir.join(&cover_rel);
    assert_eq!(fs::read(&cover_path).unwrap(), png(24, 18, [220, 30, 30, 255]));
    assert!(!dir.join("files/cover.png").exists(), "不得再落一份固定名 cover.png");
    let mut inline_files: Vec<PathBuf> = fs::read_dir(dir.join("files/inline"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path != &cover_path)
        .collect();
    assert_eq!(inline_files.len(), 1);
    inline_files.sort();
    assert!(inline_files[0].file_name().unwrap().to_string_lossy().len() >= 12);

    let markdown = fs::read_to_string(dir.join("files/content.md")).unwrap();
    assert!(markdown.contains(&cover_rel));
    assert!(markdown.contains("files/inline/"));
    assert!(
        markdown.contains(&server.url("/missing.png")),
        "失败图片保留远程 URL"
    );
    assert!(!markdown.contains(&server.url("/inline.png")));

    let snapshot = fs::read_to_string(dir.join("files/snapshot.html")).unwrap();
    assert!(!snapshot.contains("<script"), "{snapshot}");
    assert!(!snapshot.contains("<iframe"), "{snapshot}");
    assert!(!snapshot.contains("<form"), "{snapshot}");
    assert!(!snapshot.contains("onerror"), "{snapshot}");
    assert!(!snapshot.contains("onclick"), "{snapshot}");
    assert!(snapshot.contains("inline/"), "{snapshot}");
    assert!(!snapshot.contains("files/inline/"), "快照内图片应相对 files/ 目录：{snapshot}");
    assert!(snapshot.contains(&server.url("/missing.png")), "{snapshot}");
    assert!(snapshot.contains("class=\"intro\""));
    assert!(snapshot.contains("style=\"color:red\""));

    let json = read_json(&dir);
    assert_eq!(json["kind"], "article");
    assert_eq!(json["status"], "inbox");
    assert_eq!(json["author"], "作者甲");
    assert_eq!(json["reading_min"], 6);
    assert_eq!(json["cover"].as_str(), Some(cover_rel.as_str()));

    // 内联图片解码后的宽高必须随条目落盘，路径与 content.md 引用完全一致。
    let inline_rel = format!(
        "files/inline/{}",
        inline_files[0].file_name().unwrap().to_string_lossy()
    );
    assert_eq!(
        item.inline_images,
        vec![
            // PNG 封面复用内容校验命名，与正文引用同一文件，不重复保存字节。
            InlineImage {
                path: cover_rel.clone(),
                width: 24,
                height: 18,
            },
            InlineImage {
                path: inline_rel.clone(),
                width: 12,
                height: 12,
            },
        ],
        "首图与内联图的尺寸都要写进 item.json"
    );
    assert!(
        markdown.contains(&inline_rel),
        "content.md 引用路径必须与 inline_images 的 path 完全一致"
    );
    let stored_inline = json["inline_images"]
        .as_array()
        .expect("item.json 应含 inline_images");
    assert_eq!(stored_inline.len(), 2, "cover 与 inline 都要进尺寸表");
    assert_eq!(stored_inline[0]["path"], cover_rel.as_str());
    assert_eq!(stored_inline[0]["width"], 24);
    assert_eq!(stored_inline[0]["height"], 18);
    assert_eq!(stored_inline[1]["path"], inline_rel);
    assert_eq!(stored_inline[1]["width"], 12);
    assert_eq!(stored_inline[1]["height"], 12);

    let mut search = filter();
    search.text = "独特正文短语".to_string();
    let page = backend.query(&search, Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1, "正文应命中搜索");
    assert_eq!(page.items[0].id, id);

    let doc = backend.article(&id).unwrap();
    assert!(doc.markdown_path.is_file());
    // 带正文 HTML 的文章仍有网页快照
    assert!(doc.html_path.as_ref().is_some_and(|path| path.is_file()));
    assert!(doc.text.contains("独特正文短语"));

    let quiet = backend.export_quiet(&id).unwrap();
    assert!(
        quiet.xml.contains("<title>测试文章</title>"),
        "{}",
        quiet.xml
    );
    assert!(!quiet.xml.contains("<h1>"), "与标题重复的 h1 应去掉：{}", quiet.xml);
    assert!(quiet.xml.contains("<h2>小节</h2>"), "{}", quiet.xml);
    assert!(quiet.xml.contains("<ul>"), "{}", quiet.xml);
    assert!(quiet.xml.contains("<ol>"), "{}", quiet.xml);
    assert!(quiet.xml.contains("<blockquote>"), "{}", quiet.xml);
    assert!(quiet.xml.contains("<strong>"), "{}", quiet.xml);
    assert!(quiet.xml.contains("<em>"), "{}", quiet.xml);
    assert!(quiet.xml.contains("<code>"), "{}", quiet.xml);
    assert!(
        quiet.xml.contains("<a href=\"https://example.com/link\">"),
        "{}",
        quiet.xml
    );
    assert!(quiet.xml.contains("<img src=\".assets/"), "{}", quiet.xml);
    assert!(
        quiet.xml.contains("<a href=\"https://example.com/post\">原文：https://example.com/post</a>"),
        "来源应是可点击链接：{}",
        quiet.xml
    );
    assert!(
        quiet.xml.contains(&server.url("/missing.png")),
        "失败图片在 XML 里保留远程 URL"
    );
    assert_eq!(quiet.assets.len(), 2);
    assert!(quiet.assets.iter().all(|path| path.is_file()));
    let xml = quiet.xml.replace("><", ">\n<");
    println!(
        "QUIET_XML_BEGIN\n{}\nQUIET_XML_END",
        xml.lines().take(20).collect::<Vec<_>>().join("\n")
    );

    let mut reader = Reader::from_str(&quiet.xml);
    loop {
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(error) => panic!("Quiet XML 解析失败：{error}"),
        }
    }

    // 同 URL（规范化后）+ 同 markdown 去重。
    let mut duplicate = payload.clone();
    duplicate.source.url = "https://EXAMPLE.com/post/#section".to_string();
    let report = backend.save_capture(&duplicate, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 0);
    assert_eq!(report.duplicates, 1);

    // 同 URL 但正文变化，视为新文章。
    let mut changed = payload.clone();
    changed.source.url = "https://example.com/post".to_string();
    changed.article.as_mut().unwrap().markdown = "# 变化\n\n另一段内容。\n".to_string();
    let report = backend.save_capture(&changed, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    assert_eq!(report.duplicates, 0);
    assert_eq!(backend.counts().unwrap().all, 2);
    assert_eq!(backend.query(&search, Sort::AddedDesc, 0, 10).unwrap().total, 1);

    // trash/restore 不改 kind。
    backend.trash(&[id.clone()]).unwrap();
    assert_eq!(backend.item(&id).unwrap().kind, ItemKind::Article);
    backend.restore(&[id.clone()]).unwrap();
    assert_eq!(backend.item(&id).unwrap().kind, ItemKind::Article);
    assert_eq!(backend.query(&search, Sort::AddedDesc, 0, 10).unwrap().total, 1);

    // 删索引后重建，正文仍可搜索（scan 从 content.md 提取）。
    drop(backend);
    let index = library.join(".fullfold/index.db");
    let _ = fs::remove_file(&index);
    let _ = fs::remove_file(index.with_extension("db-wal"));
    let _ = fs::remove_file(index.with_extension("db-shm"));
    let backend = Fullfold::open(&library).unwrap();
    let page = backend.query(&search, Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1, "索引重建后正文仍可搜索");
    assert!(backend.article(&id).unwrap().text.contains("独特正文短语"));
}

#[test]
fn snapshot_background_failures_stay_out_of_body_hints() {
    // 回归样本：zhanghaowg.com/cat/13 的样式表引用站点自身 404 的 loading/icon 背景图。
    // 修复前这 6 张快照装饰图的失败会全部写进 item.failed_images，
    // 阅读器误报「有 6 张外链图片未能本地化（正文以占位图显示）」。
    let server = spawn_http_server();
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    let inline_ok = server.url("/inline.png");
    let inline_missing = server.url("/missing-inline.png");
    let background_missing = server.url("/assets/common/css/loading-1.gif");
    let capture_image = |url: &str, role: &str| CaptureImage {
        url: url.to_string(),
        role: role.to_string(),
        ..Default::default()
    };
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: source(),
        images: vec![
            capture_image(&inline_ok, "inline"),
            capture_image(&inline_missing, "inline"),
            capture_image(&background_missing, "snapshot"),
        ],
        article: Some(CaptureArticle {
            markdown: format!("# 货架页\n\n公告文案在这里。\n\n![正文缺失图]({inline_missing})\n"),
            html: format!(
                "<html><body><p>公告文案在这里。</p><img src=\"{inline_missing}\"><style>.load {{ background: url(\"{background_missing}\") }}</style></body></html>"
            ),
            text: String::new(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };

    let report = backend
        .save_capture(&payload, &mut |_| {})
        .unwrap();
    assert_eq!(report.accepted, 1);
    assert_eq!(
        report.failed.len(),
        1,
        "快照背景图失败不进入捕获报告：{:?}",
        report.failed
    );
    assert_eq!(report.failed[0].0, inline_missing);
    let item = backend.item(&report.items[0]).unwrap();
    assert_eq!(
        item.failed_images,
        vec![inline_missing.clone()],
        "item.failed_images 只记录正文图片失败"
    );
    // 正文里失败的图片保留远程 URL（阅读器显示占位并可提示），成功图被本地化。
    let dir = dir_of(&tmp.path().join("library"), &report.items[0]);
    let markdown = fs::read_to_string(dir.join("files/content.md")).unwrap();
    assert!(markdown.contains(&inline_missing));
    assert!(!markdown.contains(&inline_ok));
}

#[test]
fn full_document_snapshot_keeps_layout_and_localizes_images() {
    let server = spawn_http_server();
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let cover = server.url("/cover.png");
    let inline = server.url("/inline.png");
    let html = format!(
        r#"<!doctype html>
<html lang="zh"><head><meta charset="utf-8"><title>整页快照</title>
<meta http-equiv="refresh" content="0;url=https://tracker.example/">
<style>body{{margin:0;background:#fdf6ee}} .intro > p{{color:#F25C3B;font-family:"Noto Serif SC",serif}}</style>
<script>window.track=1</script></head>
<body class="post"><div class="intro" style="padding:24px" onclick="x()">
<p>完整版面段落</p>
<img src="{cover}" srcset="{cover} 2x" width="24" height="18" onerror="alert(1)">
<img src="{inline}" class="pic">
<iframe src="https://ads.example/slot"></iframe>
</div><script src="https://cdn.example/app.js"></script></body></html>"#
    );
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: source(),
        images: vec![
            CaptureImage {
                url: cover,
                alt: "封面".to_string(),
                caption: String::new(),
                width: 24,
                height: 18,
                role: "cover".to_string(),
                data_base64: None,
                author: None,
                source_url: None,
                exif: None,
                ..Default::default()
            },
            CaptureImage {
                url: inline,
                alt: "内联".to_string(),
                caption: String::new(),
                width: 12,
                height: 12,
                role: "inline".to_string(),
                data_base64: None,
                author: None,
                source_url: None,
                exif: None,
                ..Default::default()
            },
        ],
        article: Some(CaptureArticle {
            markdown: "# 整页快照\n\n完整版面段落\n".to_string(),
            html,
            text: String::new(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1, "{report:?}");
    let dir = dir_of(&library, &report.items[0]);
    let snapshot = fs::read_to_string(dir.join("files/snapshot.html")).unwrap();

    // 文档骨架与样式必须保留，否则断网打开只剩裸文字。
    assert!(snapshot.starts_with("<!doctype html>"), "{snapshot}");
    assert!(snapshot.contains("<head>"), "{snapshot}");
    assert!(snapshot.contains("<title>整页快照</title>"), "{snapshot}");
    assert!(snapshot.contains("body{margin:0"), "{snapshot}");
    assert!(snapshot.contains(".intro > p"), "{snapshot}");
    assert!(snapshot.contains(r#"class="post""#), "{snapshot}");
    assert!(snapshot.contains(r#"class="intro" style="padding:24px""#), "{snapshot}");

    // 活动内容与追踪构造必须剔除。
    assert!(!snapshot.contains("<script"), "{snapshot}");
    assert!(!snapshot.contains("window.track"), "{snapshot}");
    assert!(!snapshot.contains("onclick"), "{snapshot}");
    assert!(!snapshot.contains("onerror"), "{snapshot}");
    assert!(!snapshot.contains("http-equiv"), "{snapshot}");
    assert!(!snapshot.contains("<iframe"), "{snapshot}");
    assert!(!snapshot.contains("srcset"), "{snapshot}");

    // 已下载图片改成本地相对路径（PNG 封面与正文同用内容校验命名）。
    assert_eq!(snapshot.matches("src=\"inline/").count(), 2, "{snapshot}");
    assert!(snapshot.contains("inline/"), "{snapshot}");
    assert!(!snapshot.contains("files/cover"), "{snapshot}");
    assert!(!snapshot.contains("files/inline/"), "{snapshot}");
    assert!(!snapshot.contains(&server.url("/cover.png")), "{snapshot}");
    assert!(!snapshot.contains(&server.url("/inline.png")), "{snapshot}");

    let _ = fs::remove_dir_all(&library);
}

#[test]
fn image_capture_deduplicates_and_reports_404() {
    let server = spawn_http_server();
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("library")).unwrap();
    let cover = server.url("/cover.png");
    let missing = server.url("/missing.png");
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Images,
        source: source(),
        images: vec![
            CaptureImage {
                url: cover.clone(),
                alt: "图片一".to_string(),
                caption: "图注".to_string(),
                width: 24,
                height: 18,
                role: "inline".to_string(),
                data_base64: None,
                author: None,
                source_url: None,
                exif: None,
                ..Default::default()
            },
            CaptureImage {
                url: cover.clone(),
                alt: "重复图".to_string(),
                caption: String::new(),
                width: 0,
                height: 0,
                role: "inline".to_string(),
                data_base64: None,
                author: None,
                source_url: None,
                exif: None,
                ..Default::default()
            },
            CaptureImage {
                url: missing.clone(),
                alt: "缺失图".to_string(),
                caption: String::new(),
                width: 0,
                height: 0,
                role: "inline".to_string(),
                data_base64: None,
                author: None,
                source_url: None,
                exif: None,
                ..Default::default()
            },
        ],
        article: None,
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    assert_eq!(report.duplicates, 1);
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0], (missing.clone(), "http_404".to_string()));

    let id = report.items[0].clone();
    let item = backend.item(&id).unwrap();
    assert_eq!(item.kind, ItemKind::Image);
    assert_eq!(item.status, ItemStatus::Inbox);
    assert_eq!(item.title, "图片一");
    assert_eq!(item.source_url.as_deref(), Some("https://example.com/post"));
    assert_eq!(item.author.as_deref(), Some("作者甲"));
    let dir = dir_of(tmp.path().join("library").as_path(), &id);
    assert!(dir.join("files/original.png").is_file());
    assert!(backend.thumbnail(&id, 512).unwrap().is_file());

    // 同图再捕获：按 sha256 去重。
    let only_cover = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Images,
        source: source(),
        images: vec![payload.images[0].clone()],
        article: None,
        ..Default::default()
    };
    let report = backend.save_capture(&only_cover, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 0);
    assert_eq!(report.duplicates, 1);
}

#[test]
fn legacy_import_still_defaults_to_image_kind() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let path = write_source(
        &tmp.path().join("src"),
        "old.png",
        &png(5, 5, [1, 2, 3, 255]),
    );
    backend
        .import(vec![ImportSource::Paths(vec![path])], &mut |_| {})
        .unwrap();
    let id = backend
        .query(&filter(), Sort::AddedDesc, 0, 1)
        .unwrap()
        .items[0]
        .id
        .clone();
    let item = backend.item(&id).unwrap();
    assert_eq!(item.kind, ItemKind::Image);
    assert_eq!(item.reading_min, 0);
    assert!(item.author.is_none() && item.cover.is_none());
    backend
        .patch(
            &id,
            &Patch {
                status: Some(ItemStatus::Filed),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(backend.item(&id).unwrap().kind, ItemKind::Image);

    // 旧 item.json 没有 kind：重建索引后仍按 image 读。
    let dir = dir_of(&library, &id);
    drop(backend);
    let mut json = read_json(&dir);
    json.as_object_mut().unwrap().remove("kind");
    fs::write(
        dir.join("item.json"),
        serde_json::to_vec_pretty(&json).unwrap(),
    )
    .unwrap();
    let index = library.join(".fullfold/index.db");
    let _ = fs::remove_file(&index);
    let _ = fs::remove_file(index.with_extension("db-wal"));
    let _ = fs::remove_file(index.with_extension("db-shm"));
    let backend = Fullfold::open(&library).unwrap();
    assert_eq!(backend.item(&id).unwrap().kind, ItemKind::Image);
}

#[test]
fn article_without_source_html_skips_snapshot_file() {
    // 没有正文 HTML 的条目（提取失败 / 旧版扩展）不应落盘替身 snapshot.html，
    // 桌面端会自动只呈现「纯净阅读」。
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://x.com/alice/status/1".to_string(),
            title: "X 推文".to_string(),
            site: "x.com".to_string(),
            author: Some("Alice (@alice)".to_string()),
            published_at: Some("2026-12-06".to_string()),
            excerpt: None,
            private_url: None,
        },
        images: Vec::new(),
        article: Some(CaptureArticle {
            markdown: "第一条正文。\n\n---\n\n第二条正文。".to_string(),
            html: String::new(),
            text: String::new(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };

    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let dir = dir_of(&library, &id);
    assert!(dir.join("files/content.md").is_file());
    assert!(!dir.join("files/snapshot.html").exists());
    let item = backend.item(&id).unwrap();
    assert_eq!(item.kind, ItemKind::Article);
    assert!(item.cover.is_none());
}

#[test]
fn clear_failed_images_patch_clears_and_persists_after_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/posts/dismiss".to_string(),
            title: "提示条测试".to_string(),
            site: "example.com".to_string(),
            author: None,
            published_at: None,
            excerpt: None,
            private_url: None,
        },
        images: Vec::new(),
        article: Some(CaptureArticle {
            markdown: "正文内容。".to_string(),
            html: String::new(),
            text: String::new(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let dir = dir_of(&library, &id);

    // 模拟历史下载失败记录：真相源是 item.json。
    drop(backend);
    let mut json = read_json(&dir);
    json["failed_images"] = serde_json::json!([
        "https://cdn.example.com/a.avif",
        "https://cdn.example.com/b.avif"
    ]);
    fs::write(dir.join("item.json"), serde_json::to_vec_pretty(&json).unwrap()).unwrap();

    let backend = Fullfold::open(&library).unwrap();
    let before = backend.item(&id).unwrap();
    assert_eq!(before.failed_images.len(), 2);
    assert!(!before.failed_images_dismissed);

    // 点提示条 ×：清空失败记录并持久记住用户已关闭。
    let patched = backend
        .patch(
            &id,
            &Patch {
                clear_failed_images: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(patched.failed_images.is_empty());
    assert!(patched.failed_images_dismissed);

    // 重启（重新打开图库）后仍保持关闭：改→存→重新读取。
    drop(backend);
    let backend = Fullfold::open(&library).unwrap();
    let after = backend.item(&id).unwrap();
    assert!(after.failed_images.is_empty());
    assert!(after.failed_images_dismissed);
    let json = read_json(&dir);
    assert_eq!(json["failed_images"], serde_json::json!([]));
    assert_eq!(json["failed_images_dismissed"], serde_json::json!(true));
}

#[test]
fn legacy_item_json_without_inline_images_stays_readable() {
    let server = spawn_http_server();
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let report = backend
        .save_capture(&article_payload(&server), &mut |_| {})
        .unwrap();
    let id = report.items[0].clone();
    let dir = dir_of(&library, &id);

    // 模拟旧版本写入的 item.json：删掉新增的可选字段。
    let mut json = read_json(&dir);
    json.as_object_mut().unwrap().remove("inline_images");
    fs::write(dir.join("item.json"), serde_json::to_vec_pretty(&json).unwrap()).unwrap();

    let item = backend.item(&id).unwrap();
    assert!(
        item.inline_images.is_empty(),
        "缺少 inline_images 的旧条目必须能读成空表"
    );
}

#[test]
fn legacy_item_json_without_image_widths_stays_readable_and_patch_persists() {
    let server = spawn_http_server();
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let report = backend
        .save_capture(&article_payload(&server), &mut |_| {})
        .unwrap();
    let id = report.items[0].clone();
    let dir = dir_of(&library, &id);

    // 旧文章条目的 item.json 没有 image_widths：读取为空表，全部图片默认 100%。
    let mut json = read_json(&dir);
    json.as_object_mut().unwrap().remove("image_widths");
    fs::write(dir.join("item.json"), serde_json::to_vec_pretty(&json).unwrap()).unwrap();
    let legacy = Fullfold::open(&library).unwrap().item(&id).unwrap();
    assert!(legacy.image_widths.is_empty(), "缺少 image_widths 的旧文章必须兼容为空表");

    // 调宽后写回：脏值夹紧到 25–100，100% 不落库；重启后精确保持。
    let widths = std::collections::BTreeMap::from([
        ("files/inline/a.png".to_string(), 62u8),
        ("files/inline/b.png".to_string(), 100u8),
        ("files/inline/c.png".to_string(), 5u8),
        ("files/inline/d.png".to_string(), 240u8),
    ]);
    let backend = Fullfold::open(&library).unwrap();
    let updated = backend
        .patch(
            &id,
            &Patch {
                image_widths: Some(widths),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.image_widths.get("files/inline/a.png"), Some(&62));
    assert_eq!(updated.image_widths.get("files/inline/b.png"), None, "100% 不落库");
    assert_eq!(updated.image_widths.get("files/inline/c.png"), Some(&25));
    assert!(!updated.image_widths.contains_key("files/inline/d.png"), "夹紧到 100% 后不落库");

    drop(backend);
    let reopened = Fullfold::open(&library).unwrap().item(&id).unwrap();
    assert_eq!(reopened.image_widths.get("files/inline/a.png"), Some(&62));
    let json = read_json(&dir);
    assert_eq!(json["image_widths"]["files/inline/a.png"], serde_json::json!(62));
    assert!(json["image_widths"].get("files/inline/b.png").is_none());
}

fn to_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[test]
fn article_capture_saves_site_icon_and_ignores_invalid_icon() {
    let server = spawn_http_server();
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();

    let mut payload = article_payload(&server);
    payload.site_icon = Some(format!(
        "data:image/png;base64,{}",
        to_base64(&png(64, 64, [10, 20, 30, 255]))
    ));
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let item = backend.item(&id).unwrap();
    assert_eq!(item.site_icon.as_deref(), Some("files/site-icon.png"));
    let dir = dir_of(&library, &id);
    assert!(dir.join("files/site-icon.png").is_file());
    let json = read_json(&dir);
    assert_eq!(json["site_icon"], "files/site-icon.png");

    // 损坏/非 PNG 的图标：文章照常入库，只是没有图标文件与字段。
    let mut bad = article_payload(&server);
    bad.source.url = "https://example.com/other-post".to_string();
    bad.site_icon = Some("data:image/png;base64,bm90LWEtcG5n".to_string());
    let report = backend.save_capture(&bad, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1, "图标无效不能拖垮文章捕获");
    let bad_id = report.items[0].clone();
    let bad_item = backend.item(&bad_id).unwrap();
    assert_eq!(bad_item.site_icon, None);
    let bad_dir = dir_of(&library, &bad_id);
    assert!(!bad_dir.join("files/site-icon.png").is_file());
    assert!(
        read_json(&bad_dir).get("site_icon").is_none(),
        "没有图标时 item.json 不应出现空字段"
    );
}

#[test]
fn article_capture_saves_author_avatar_and_ignores_invalid_avatar() {
    let server = spawn_http_server();
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();

    let mut payload = article_payload(&server);
    let main_avatar = png(192, 192, [10, 20, 30, 255]);
    payload.author_avatar = Some(format!(
        "data:image/png;base64,{}",
        to_base64(&main_avatar)
    ));
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let dir = dir_of(&library, &id);
    let saved_avatar = fs::read(dir.join("files/avatar.png")).unwrap();
    assert_eq!(saved_avatar, main_avatar);
    let decoded = image::load_from_memory(&saved_avatar).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (192, 192));
    let json = read_json(&dir);
    assert_eq!(json["author_avatar"], "files/avatar.png");
    // 头像不占正文配图清单名额、也不写进 inline_images。
    assert!(!json["inline_images"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["path"] == "files/avatar.png"));

    // 损坏/非 PNG 的头像：文章照常入库，只是没有头像文件与字段。
    let mut bad = article_payload(&server);
    bad.source.url = "https://example.com/other-avatar-post".to_string();
    bad.author_avatar = Some("data:image/png;base64,bm90LWEtcG5n".to_string());
    let report = backend.save_capture(&bad, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1, "头像无效不能拖垮文章捕获");
    let bad_id = report.items[0].clone();
    let bad_dir = dir_of(&library, &bad_id);
    assert!(!bad_dir.join("files/avatar.png").is_file());
    assert!(
        read_json(&bad_dir).get("author_avatar").is_none(),
        "没有头像时 item.json 不应出现空字段"
    );

    // 解码合法但超过 256KB 上限的头像同样拒绝，文章照常入库。
    let mut noise = vec![0u8; 512 * 512 * 4];
    let mut state = 0x1234_5678u32;
    for byte in &mut noise {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *byte = (state >> 24) as u8;
    }
    let mut oversized_png = Vec::new();
    PngEncoder::new(&mut oversized_png)
        .write_image(&noise, 512, 512, ExtendedColorType::Rgba8)
        .unwrap();
    assert!(oversized_png.len() > 256 * 1024);
    let mut oversized = article_payload(&server);
    oversized.source.url = "https://example.com/oversized-avatar-post".to_string();
    oversized.author_avatar = Some(format!(
        "data:image/png;base64,{}",
        to_base64(&oversized_png)
    ));
    let report = backend.save_capture(&oversized, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1, "超限头像不能拖垮文章捕获");
    let oversized_dir = dir_of(&library, &report.items[0]);
    assert!(!oversized_dir.join("files/avatar.png").is_file());
    assert!(read_json(&oversized_dir).get("author_avatar").is_none());
}

#[test]
fn duplicate_article_keeps_old_avatar_and_refresh_replaces_it() {
    let server = spawn_http_server();
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();

    // 模拟旧记录里的 96×96 头像。
    let old_avatar = png(96, 96, [8, 16, 24, 255]);
    let new_avatar = png(192, 192, [64, 32, 16, 255]);
    let mut payload = article_payload(&server);
    payload.author_avatar = Some(format!("data:image/png;base64,{}", to_base64(&old_avatar)));
    let saved = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(saved.accepted, 1);
    let id = saved.items[0].clone();
    let dir = dir_of(&library, &id);
    let avatar_path = dir.join("files/avatar.png");
    assert_eq!(fs::read(&avatar_path).unwrap(), old_avatar);
    let old_sha = sha256_hex(&fs::read(&avatar_path).unwrap());

    // 普通重复保存不会覆盖旧头像（字节与 SHA 均不变）。
    payload.author_avatar = Some(format!("data:image/png;base64,{}", to_base64(&new_avatar)));
    let duplicate = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(duplicate.duplicates, 1);
    assert_eq!(duplicate.items, vec![id.clone()]);
    assert_eq!(fs::read(&avatar_path).unwrap(), old_avatar);
    assert_eq!(sha256_hex(&fs::read(&avatar_path).unwrap()), old_sha);

    // 强制重抓才写新头像。
    payload.refresh = true;
    let refreshed = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(refreshed.items, vec![id]);
    let updated = fs::read(&avatar_path).unwrap();
    assert_eq!(updated, new_avatar);
    assert_ne!(sha256_hex(&updated), old_sha);
    let decoded = image::load_from_memory(&updated).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (192, 192));
}

#[test]
fn quote_avatar_files_stay_independent_and_update_on_recapture() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let main_avatar = png(192, 192, [10, 20, 30, 255]);
    let quote_avatar = png(96, 96, [30, 20, 10, 255]);
    let source = CaptureSource {
        url: "https://x.com/alice/status/123".into(),
        title: "原帖".into(),
        ..Default::default()
    };
    let mut payload = CapturePayload {
        kind: CaptureKind::Article,
        source,
        author_avatar: Some(to_base64(&main_avatar)),
        article: Some(CaptureArticle {
            markdown: concat!(
                "正文。\n\n",
                "> **引用 Bob** <!--fullfold-quote-avatar:files/quote-avatar-1.png-->\n",
                ">\n> 引用正文。\n\n",
                "> **引用 Bob** <!--fullfold-quote-avatar:files/quote-avatar-2.png-->\n\n",
                "> **引用 Carol** <!--fullfold-quote-avatar:files/quote-avatar-3.png-->\n\n",
                "```md\n> **示例** <!--fullfold-quote-avatar:files/quote-avatar-4.png-->\n```\n"
            ).into(),
            quote_avatars: vec![
                Some(to_base64(&quote_avatar)),
                Some(to_base64(&quote_avatar)),
                Some("invalid".into()),
            ],
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    assert!(report.failed.is_empty());
    let id = &report.items[0];
    let dir = dir_of(&library, id);
    let files = dir.join("files");
    assert_eq!(fs::read(files.join("avatar.png")).unwrap(), main_avatar);
    assert_eq!(fs::read(files.join("quote-avatar-1.png")).unwrap(), quote_avatar);
    assert!(!files.join("quote-avatar-2.png").exists());
    let markdown = fs::read_to_string(files.join("content.md")).unwrap();
    assert_eq!(markdown.matches("quote-avatar-1.png").count(), 2);
    assert!(!markdown.contains("quote-avatar-3.png"));
    assert!(markdown.contains("**示例** <!--fullfold-quote-avatar:files/quote-avatar-4.png-->"));
    let item = read_json(&dir);
    assert!(item["inline_images"].as_array().is_none_or(Vec::is_empty));
    assert!(item["cover"].is_null());
    assert!(item["failed_images"].as_array().is_none_or(Vec::is_empty));

    let new_avatar = png(96, 96, [20, 30, 40, 255]);
    payload.refresh = true;
    payload.article.as_mut().unwrap().quote_avatars[0] = Some(to_base64(&new_avatar));
    let refreshed = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(refreshed.items, report.items);
    assert_eq!(fs::read(files.join("quote-avatar-1.png")).unwrap(), new_avatar);
    assert_eq!(fs::read(files.join("avatar.png")).unwrap(), main_avatar);
}

#[test]
fn complete_article_capture_retries_without_creating_a_partial_item() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path()).unwrap();
    let image_url = "https://example.com/illustration.png";
    let mut payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://x.com/alice/status/456".into(),
            title: "独立标题".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: format!("开头。\n\n![]({image_url})\n\n结尾。"),
            require_all_images: true,
            ..Default::default()
        }),
        images: vec![CaptureImage {
            url: image_url.into(),
            role: "inline".into(),
            data_base64: Some("not a png".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(backend.save_capture(&payload, &mut |_| {}).is_err());
    assert!(item_dirs(tmp.path()).is_empty());
    payload.images[0].data_base64 = Some(to_base64(&png(32, 24, [40, 50, 60, 255])));
    let saved = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(saved.accepted, 1);
    let duplicate = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(duplicate.items, saved.items);
    assert_eq!(duplicate.duplicates, 1);
    assert_eq!(item_dirs(tmp.path()).len(), 1);
}

#[test]
fn legacy_item_without_author_avatar_reads_as_none() {
    let server = spawn_http_server();
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let payload = article_payload(&server);
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let dir = dir_of(&library, &id);
    let mut json = read_json(&dir);
    assert!(json.as_object_mut().unwrap().remove("author_avatar").is_none());
    fs::write(
        dir.join("item.json"),
        serde_json::to_vec_pretty(&json).unwrap(),
    )
    .unwrap();
    let item = backend.item(&id).unwrap();
    assert_eq!(item.id, id);
    assert_eq!(item.author_avatar, None);
}

#[test]
fn page_summary_exposes_site_icon_and_hides_missing_file() {
    let server = spawn_http_server();
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let mut payload = article_payload(&server);
    payload.site_icon = Some(format!(
        "data:image/png;base64,{}",
        to_base64(&png(64, 64, [1, 2, 3, 255]))
    ));
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();

    let page = backend.query(&filter(), Sort::AddedDesc, 0, 10).unwrap();
    let summary = page.items.iter().find(|item| item.id == id).unwrap();
    let icon = summary
        .site_icon
        .as_ref()
        .expect("采集到图标时摘要应带绝对路径");
    assert!(
        icon.is_absolute(),
        "摘要里的站点图标必须是绝对路径：{}",
        icon.display()
    );
    assert!(icon.ends_with("files/site-icon.png"), "{}", icon.display());
    assert!(icon.is_file());

    // 文件被删掉后，下一次查询回退为 None（界面显示地球图标）。
    fs::remove_file(icon).unwrap();
    let page = backend.query(&filter(), Sort::AddedDesc, 0, 10).unwrap();
    let summary = page.items.iter().find(|item| item.id == id).unwrap();
    assert_eq!(summary.site_icon, None);
}

#[test]
fn page_summary_resolves_trashed_site_icon() {
    let server = spawn_http_server();
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let mut payload = article_payload(&server);
    payload.site_icon = Some(format!(
        "data:image/png;base64,{}",
        to_base64(&png(64, 64, [4, 5, 6, 255]))
    ));
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    backend.trash(&[id.clone()]).unwrap();

    let mut filter = filter();
    filter.trashed = true;
    let page = backend.query(&filter, Sort::AddedDesc, 0, 10).unwrap();
    let summary = page.items.iter().find(|item| item.id == id).unwrap();
    let icon = summary
        .site_icon
        .as_ref()
        .expect("回收站条目也应解析站点图标");
    assert!(icon.is_file(), "{}", icon.display());
    assert!(
        icon.components()
            .any(|component| component.as_os_str() == "trash"),
        "回收站图标应指向 .fullfold/trash：{}",
        icon.display()
    );
}

/// 全透明占位图（真实缺陷里的 files/cover.png：alpha 全 0）不得进正文与封面；
/// 半透明、白底等有真实内容的图必须正常落库。
#[test]
fn fully_transparent_images_are_rejected_from_body_and_cover() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();

    let placeholder = "https://example.com/placeholder.png";
    let half_alpha = "https://example.com/half-alpha.png";
    let white = "https://example.com/white.png";
    let image = |url: &str, role: &str, bytes: Vec<u8>| CaptureImage {
        url: url.to_string(),
        alt: String::new(),
        caption: String::new(),
        width: 0,
        height: 0,
        role: role.to_string(),
        data_base64: Some(format!("data:image/png;base64,{}", to_base64(&bytes))),
        author: None,
        source_url: None,
        exif: None,
        ..Default::default()
    };
    let markdown = format!(
        "# 透明占位图\n\n正文短语在这里。\n\n![占位]({placeholder})\n![半透明]({half_alpha})\n![白底]({white})\n"
    );
    let html = format!(
        "<html><body><h1>透明占位图</h1><p>正文短语在这里。</p><img src=\"{placeholder}\"><img src=\"{half_alpha}\"><img src=\"{white}\"></body></html>"
    );
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: source(),
        images: vec![
            // 120×64 全透明 PNG，与真实缺陷里的 cover.png 同形态。
            image(placeholder, "cover", png(120, 64, [0, 0, 0, 0])),
            // 半透明红与不透明白：有可见内容，必须正常落库。
            image(half_alpha, "inline", png(8, 8, [255, 0, 0, 128])),
            image(white, "inline", png(8, 8, [255, 255, 255, 255])),
        ],
        article: Some(CaptureArticle {
            markdown,
            html,
            text: String::new(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };

    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    // 透明占位图静默跳过：不算「未本地化图」失败，避免信息栏出现无意义的提示。
    assert!(report.failed.is_empty(), "{:?}", report.failed);

    let id = report.items[0].clone();
    let item = backend.item(&id).unwrap();
    assert_eq!(item.cover, None, "全透明封面不得占用 cover");
    assert_eq!(item.inline_images.len(), 2, "半透明/白底图正常落库");
    assert!(!item.failed_images.iter().any(|url| url == placeholder));

    let dir = dir_of(&library, &id);
    assert!(!dir.join("files/cover.png").is_file(), "透明封面不应写盘");
    let inline_files: Vec<PathBuf> = fs::read_dir(dir.join("files/inline"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    assert_eq!(inline_files.len(), 2, "{inline_files:?}");

    let markdown = fs::read_to_string(dir.join("files/content.md")).unwrap();
    assert!(
        !markdown.contains(placeholder),
        "透明占位图引用应删除：{markdown}"
    );
    assert_eq!(markdown.matches("files/inline/").count(), 2, "{markdown}");
}

/// 回归：重复文章默认只合并标签，不重抓正文；refresh=true 才原地刷新且 ID 不变。
#[test]
fn duplicate_refresh_updates_content_in_place_and_merges_tags() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path()).unwrap();
    let first = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: source(),
        article: Some(CaptureArticle {
            markdown: "# 原始标题\n\n旧正文。\n".to_string(),
            html: "<h1>原始标题</h1><p>旧正文。</p>".to_string(),
            text: "原始标题 旧正文。".to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        tags: vec!["旧标签".to_string()],
        ..Default::default()
    };
    let report = backend.save_capture(&first, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let content_path = backend.original_path(&id).unwrap();

    // 普通重复（正文未变）：只合并标签/文件夹，不重抓正文。
    let mut duplicate = first.clone();
    duplicate.tags = vec!["新标签".to_string()];
    let report = backend.save_capture(&duplicate, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 0);
    assert_eq!(report.duplicates, 1);
    assert_eq!(report.items, vec![id.clone()]);
    assert!(fs::read_to_string(&content_path).unwrap().contains("旧正文"));
    let tags = backend.item(&id).unwrap().tags;
    assert!(tags.iter().any(|tag| tag == "新标签"), "标签应合并：{tags:?}");

    // refresh=true（正文已变化）：同一 ID 原地刷新正文，且不会新增条目。
    duplicate.article.as_mut().unwrap().markdown = "# 新标题\n\n新正文。\n".to_string();
    duplicate.article.as_mut().unwrap().html = "<h1>新标题</h1><p>新正文。</p>".to_string();
    duplicate.refresh = true;
    let report = backend.save_capture(&duplicate, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 0);
    assert_eq!(report.duplicates, 1);
    assert_eq!(report.items, vec![id.clone()]);
    assert!(fs::read_to_string(&content_path).unwrap().contains("新正文"));
    assert_eq!(backend.counts().unwrap().all, 1);
}

#[test]
fn recapture_preview_overwrite_with_backup_reanchor_and_create_new() {
    use fullfold_core::recapture::RecaptureChoice;
    use fullfold_core::Highlight;

    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();

    let old_md = "第一段介绍。\n重点保留语句。\n待删改旧段落。\n";
    let first = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/posts/recapture-test".to_string(),
            title: "旧标题".to_string(),
            site: "example.com".to_string(),
            author: Some("alice".to_string()),
            published_at: Some("2026-12-01".to_string()),
            excerpt: None,
            private_url: None,
        },
        images: Vec::new(),
        article: Some(CaptureArticle {
            markdown: old_md.to_string(),
            html: "<p>第一段介绍。</p><p>重点保留语句。</p><p>待删改旧段落。</p>".to_string(),
            text: old_md.to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };
    let saved = backend.save_capture(&first, &mut |_| {}).unwrap();
    let old_id = saved.items[0].clone();

    let keep_start = old_md.find("重点保留语句。").unwrap();
    let gone_start = old_md.find("待删改旧段落。").unwrap();
    backend
        .patch(
            &old_id,
            &fullfold_core::Patch {
                highlights: Some(vec![
                    Highlight {
                        id: "hl_keep".to_string(),
                        start: keep_start,
                        end: keep_start + "重点保留语句。".len(),
                        quote: "重点保留语句。".to_string(),
                        color: "yellow".to_string(),
                        note: "保留的批注".to_string(),
                        prefix: "第一段介绍。\n".to_string(),
                        suffix: "\n待删改".to_string(),
                        ..Default::default()
                    },
                    Highlight {
                        id: "hl_gone".to_string(),
                        start: gone_start,
                        end: gone_start + "待删改旧段落。".len(),
                        quote: "待删改旧段落。".to_string(),
                        color: "blue".to_string(),
                        note: "原文改写后须留作笔记".to_string(),
                        ..Default::default()
                    },
                ]),
                ..Default::default()
            },
        )
        .unwrap();

    let new_md = "新增导语。\n\n第一段介绍。  \n重点保留语句。\n全新结尾。\n";
    let mut updated_payload = first.clone();
    updated_payload.source.title = "新标题".to_string();
    updated_payload.author_avatar = Some(format!(
        "data:image/png;base64,{}",
        to_base64(&png(192, 192, [10, 20, 30, 255]))
    ));
    updated_payload.article.as_mut().unwrap().markdown = new_md.to_string();

    // 1. 预演差异与批注保留评估。
    let preview = backend
        .preview_article_recapture(&old_id, &updated_payload)
        .unwrap();
    assert!(preview.content_changed);
    assert!(preview.title_changed);
    assert!(preview.avatar_added);
    assert_eq!(preview.highlights.total, 2);
    assert_eq!(preview.highlights.exact_preserved, 1);
    assert_eq!(preview.highlights.detached, 1);
    assert!(!preview.highlights.all_anchored());

    // 2. 选择「新建一个剪藏」：原条目与高亮不动，新条目另存。
    let created = backend
        .apply_article_recapture(&old_id, &updated_payload, RecaptureChoice::CreateNew, &mut |_| {})
        .unwrap();
    assert_eq!(created.accepted, 1);
    assert_eq!(created.duplicates, 0);
    let new_id = created.items[0].clone();
    assert_ne!(new_id, old_id);
    assert_eq!(backend.counts().unwrap().all, 2);
    assert_eq!(backend.item(&old_id).unwrap().title, "旧标题");
    assert_eq!(backend.item(&old_id).unwrap().highlights.len(), 2);

    // 3. 选择「覆盖当前剪藏」：自动备份旧版本、写入新正文、原位重锚并保留失锚批注。
    let overwritten = backend
        .apply_article_recapture(&old_id, &updated_payload, RecaptureChoice::Overwrite, &mut |_| {})
        .unwrap();
    assert_eq!(overwritten.items, vec![old_id.clone()]);
    let old_dir = dir_of(&library, &old_id);
    let backups: Vec<_> = fs::read_dir(old_dir.join(".recapture-backup"))
        .unwrap()
        .filter_map(Result::ok)
        .collect();
    assert_eq!(backups.len(), 1);
    let backup_md = fs::read_to_string(backups[0].path().join("content.md")).unwrap();
    assert!(backup_md.contains("待删改旧段落。"));

    let refreshed = backend.item(&old_id).unwrap();
    assert_eq!(refreshed.title, "新标题");
    assert_eq!(refreshed.highlights.len(), 2);
    let kept = refreshed.highlights.iter().find(|h| h.id == "hl_keep").unwrap();
    assert_eq!(&new_md[kept.start..kept.end], "重点保留语句。");
    assert_eq!(kept.note, "保留的批注");
    let detached = refreshed.highlights.iter().find(|h| h.id == "hl_gone").unwrap();
    assert_eq!(detached.start, 0);
    assert_eq!(detached.end, 0);
    assert_eq!(detached.quote, "待删改旧段落。");
    assert_eq!(detached.note, "原文改写后须留作笔记");

    // 4. 覆盖后 sha256 已同步更新：再次以同一内容普通剪藏必须命中去重，绝不新建重复条目。
    let repeat = backend.save_capture(&updated_payload, &mut |_| {}).unwrap();
    assert_eq!(repeat.duplicates, 1, "覆盖后二次相同剪藏必须命中 sha256 去重");
    assert_eq!(repeat.accepted, 0);
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[n as usize & 63] as char } else { '=' });
    }
    out
}

/// 封面只作列表封面、正文 Markdown 未引用时，不得再混入 inline_images 尺寸表。
#[test]
fn unreferenced_cover_stays_out_of_inline_images() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let backend = Fullfold::open(&library).unwrap();
    let cover = png(24, 18, [220, 30, 30, 255]);
    let inline = png(12, 12, [30, 180, 30, 255]);
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/wechat-like".to_string(),
            title: "封面不入正文尺寸表".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        images: vec![
            CaptureImage {
                url: "https://example.com/cover.png".to_string(),
                role: "cover".to_string(),
                data_base64: Some(format!("data:image/png;base64,{}", base64(&cover))),
                ..Default::default()
            },
            CaptureImage {
                url: "https://example.com/inline.png".to_string(),
                role: "inline".to_string(),
                data_base64: Some(format!("data:image/png;base64,{}", base64(&inline))),
                ..Default::default()
            },
        ],
        article: Some(CaptureArticle {
            markdown: "正文段落\n\n![正文图](https://example.com/inline.png)\n".to_string(),
            html: "<!doctype html><html><body><p>正文段落</p><img src=\"https://example.com/inline.png\"></body></html>".to_string(),
            text: "正文段落".to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).expect("文章捕获");
    assert_eq!(report.accepted, 1, "{report:?}");
    let item = backend.item(&report.items[0]).unwrap();
    assert!(item.cover.is_some(), "封面文件仍应正常保存");
    assert_eq!(item.inline_images.len(), 1, "{:?}", item.inline_images);
    assert!(
        item.inline_images[0].path.starts_with("files/inline/"),
        "未引用的封面不得进入 inline_images：{:?}",
        item.inline_images
    );
}
