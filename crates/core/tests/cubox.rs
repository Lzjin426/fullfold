use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Filter,
    Highlight, ImportSource, ItemKind, Patch, ScopeFilter, Sort, Fullfold,
};

fn png_bytes(color: [u8; 4]) -> Vec<u8> {
    let pixels: Vec<u8> = color.iter().copied().cycle().take(4 * 4 * 4).collect();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, 4, 4, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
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
fn inline_base64_capture_tags_folders_and_scope_separation() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let fld = backend.create_folder("UI&UX", None).unwrap();

    // 1. 本地导入一张图（仅属于 Gallery，不应出现在 Clips）
    let local_png = png_bytes([220, 40, 40, 255]);
    backend
        .import(
            vec![ImportSource::Bytes {
                bytes: local_png,
                filename: "local.png".to_string(),
            }],
            &mut |_| {},
        )
        .unwrap();

    // 2. 扩展直接上传图片字节捕获一篇文章（不依赖任何公网连接！）
    let cover_b64 = format!(
        "data:image/png;base64,{}",
        to_base64(&png_bytes([30, 120, 220, 255]))
    );
    let inline_b64 = to_base64(&png_bytes([40, 200, 90, 255]));
    let payload = CapturePayload {
        video: None,
        videos: Vec::new(),
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://x.com/leyang/status/123456".to_string(),
            title: "Vibe Design Tips 改进总结".to_string(),
            site: "x.com".to_string(),
            author: Some("@leyang".to_string()),
            published_at: Some("2026-11-22".to_string()),
            excerpt: Some("74 项交互细节改进".to_string()),
            private_url: None,
        },
        images: vec![
            CaptureImage {
                url: "https://pbs.twimg.com/media/cover.png".to_string(),
                alt: "封面".to_string(),
                role: "cover".to_string(),
                data_base64: Some(cover_b64),
                author: None,
                source_url: None,
                ..Default::default()
            },
            CaptureImage {
                url: "https://pbs.twimg.com/media/inline.png".to_string(),
                alt: "内图".to_string(),
                role: "inline".to_string(),
                data_base64: Some(inline_b64),
                author: None,
                source_url: None,
                ..Default::default()
            },
        ],
        article: Some(CaptureArticle {
            markdown: "# Vibe Design Tips\n\n鼠标斜着移向子菜单时可以多等一下。\n\n![内图](https://pbs.twimg.com/media/inline.png)\n\n| 项目 | 结果 |\n| --- | --- |\n| 延迟 | 顺滑 |\n".to_string(),
            html: String::new(),
            text: String::new(),
            reading_min: 3,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        tags: vec!["Design".to_string(), "X".to_string()],
        folders: vec![fld.id.clone()],
        note: "重点参考子菜单三角容差".to_string(),
        site_icon: None,
        author_avatar: None,
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    assert!(report.failed.is_empty());
    let art_id = report.items[0].clone();

    // 3. 扩展上传一张来自网页的单图（归入 Gallery 图库，不混进三栏 Clips 文章流）
    let web_img_b64 = to_base64(&png_bytes([250, 200, 30, 255]));
    let img_report = backend
        .save_capture(
            &CapturePayload {
                video: None,
                refresh: false,
                kind: CaptureKind::Images,
                source: CaptureSource {
                    url: "https://x.com/leyang/status/999".to_string(),
                    title: "图片 pbs.twimg.com".to_string(),
                    site: "x.com".to_string(),
                    ..Default::default()
                },
                images: vec![CaptureImage {
                    url: "https://pbs.twimg.com/media/single.png".to_string(),
                    alt: "X 配图".to_string(),
                    role: "inline".to_string(),
                    data_base64: Some(web_img_b64),
                    author: None,
                    source_url: None,
                    ..Default::default()
                }],
                tags: vec!["design".to_string()],
                ..Default::default()
            },
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(img_report.accepted, 1);

    // 验证空间分离：Gallery 含全部 2 张图（本地 + 网页），Clips 仅含 1 篇文章
    let g_counts = backend.counts_for(Some(ScopeFilter::Gallery)).unwrap();
    let c_counts = backend.counts_for(Some(ScopeFilter::Clips)).unwrap();
    assert_eq!(g_counts.all, 2);
    assert_eq!(c_counts.all, 1);
    assert_eq!(c_counts.unread, 1);

    // 验证多词搜索（中文短词 + 英文词组合）
    let hit = backend
        .query(
            &Filter {
                scope: Some(ScopeFilter::Clips),
                text: "vibe 菜单".to_string(),
                ..Default::default()
            },
            Sort::AddedDesc,
            0,
            20,
        )
        .unwrap();
    assert_eq!(hit.total, 1);
    assert_eq!(hit.items[0].id, art_id);
    assert_eq!(hit.items[0].author.as_deref(), Some("@leyang"));
    assert!(hit.items[0].has_cover);
    assert!(!hit.items[0].read);

    // 验证按 URL 查找去重提示
    assert_eq!(
        backend
            .find_by_source_url("https://x.com/leyang/status/123456/")
            .unwrap()
            .as_deref(),
        Some(art_id.as_str())
    );

    // 4. 划词高亮 + 已读状态 + 搜索高亮批注 + Quiet Markdown 导出
    let hl = Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
        id: "hl_01".to_string(),
        start: 20,
        end: 50,
        quote: "鼠标斜着移向子菜单时可以多等一下".to_string(),
        color: "yellow".to_string(),
        note: "三角容差核心技巧".to_string(),
        created_at: 1_700_000_000_000,
    };
    let updated = backend
        .patch(
            &art_id,
            &Patch {
                read: Some(true),
                read_progress: Some(0.65),
                highlights: Some(vec![hl]),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(updated.read);
    assert_eq!(updated.highlights.len(), 1);
    assert_eq!(updated.tags, vec!["design", "x"]);
    assert_eq!(updated.folders, vec![fld.id]);

    let c_counts2 = backend.counts_for(Some(ScopeFilter::Clips)).unwrap();
    assert_eq!(c_counts2.unread, 0);
    assert_eq!(c_counts2.highlighted, 1);

    let hl_search = backend
        .query(
            &Filter {
                scope: Some(ScopeFilter::Clips),
                has_highlights: true,
                text: "三角容差".to_string(),
                ..Default::default()
            },
            Sort::AddedDesc,
            0,
            20,
        )
        .unwrap();
    assert_eq!(hl_search.total, 1);
    assert_eq!(hl_search.items[0].highlight_count, 1);
    assert!(hl_search.items[0].read);

    // 验证 Quiet XML 表格导出 & Quiet Markdown（含高亮批注）导出
    let xml_export = backend.export_quiet(&art_id).unwrap();
    assert!(xml_export.xml.contains("<table>"));
    assert!(xml_export.xml.contains("<th>项目</th>"));
    assert!(xml_export.xml.contains("<td>顺滑</td>"));

    let md_export = backend.export_quiet_markdown(&art_id, true).unwrap();
    assert!(md_export.markdown.contains("## 划词高亮与批注"));
    assert!(md_export.markdown.contains("三角容差核心技巧"));
    assert!(md_export.markdown.contains("https://x.com/leyang/status/123456"));
    assert_eq!(md_export.assets.len(), 2);

    // 验证 Kind 过滤
    let only_articles = backend
        .query(
            &Filter {
                kind: Some(ItemKind::Article),
                ..Default::default()
            },
            Sort::AddedDesc,
            0,
            20,
        )
        .unwrap();
    assert_eq!(only_articles.total, 1);

    // 验证剪藏与图库的文件夹和标签彻底隔离
    let clip_fld = backend
        .create_folder_in("阅读清单", None, ScopeFilter::Clips)
        .unwrap();
    let clip_sub = backend
        .create_folder_in("算法", Some(&clip_fld.id), ScopeFilter::Gallery)
        .unwrap();
    let gal_fld = backend
        .create_folder_in("海报灵感", None, ScopeFilter::Gallery)
        .unwrap();
    let clip_folders = backend.folders_for(Some(ScopeFilter::Clips)).unwrap();
    let gal_folders = backend.folders_for(Some(ScopeFilter::Gallery)).unwrap();
    assert!(clip_folders.iter().any(|f| f.id == clip_fld.id));
    assert!(clip_folders.iter().any(|f| f.id == clip_sub.id));
    assert!(!clip_folders.iter().any(|f| f.id == gal_fld.id));
    assert!(gal_folders.iter().any(|f| f.id == gal_fld.id));
    assert!(!gal_folders.iter().any(|f| f.id == clip_fld.id));

    backend.create_tag("待精读", ScopeFilter::Clips).unwrap();
    backend.create_tag("配色", ScopeFilter::Gallery).unwrap();
    let clip_tags = backend.tags_for(Some(ScopeFilter::Clips)).unwrap();
    let gal_tags = backend.tags_for(Some(ScopeFilter::Gallery)).unwrap();
    assert!(clip_tags.iter().any(|t| t.name == "待精读" && t.count == 0));
    assert!(!clip_tags.iter().any(|t| t.name == "配色"));
    assert!(gal_tags.iter().any(|t| t.name == "配色" && t.count == 0));
    assert!(!gal_tags.iter().any(|t| t.name == "待精读"));

    backend.delete_tag("待精读", ScopeFilter::Clips).unwrap();
    let clip_tags_after = backend.tags_for(Some(ScopeFilter::Clips)).unwrap();
    assert!(!clip_tags_after.iter().any(|t| t.name == "待精读"));
}

#[test]
fn opens_legacy_tuxia_metadata_dir_seamlessly() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("legacy_lib");
    std::fs::create_dir_all(root.join(".tuxia")).unwrap();
    let backend = Fullfold::open(&root).unwrap();
    backend.create_tag("迁移标签", ScopeFilter::Clips).unwrap();
    assert!(root.join(".tuxia/library.json").is_file());
    assert!(!root.join(".fullfold").exists());
}
