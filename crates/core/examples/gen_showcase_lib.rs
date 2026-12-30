//! 生成 Fullfold 宣发用预设演示库：
//! - 剪藏空间：独立文件夹与标签 + 4 篇高质量中英文文章（含封面图、内联配图、表格、代码块、5 色划词高亮与批注）
//! - 图库空间：独立文件夹与标签 + 7 张不同纵横比的高清视觉灵感素材（自动提取主色板与缩略图）
//!
//! 用法：`cargo run -p fullfold-core --example gen_showcase_lib -- <output_dir> [assets_dir]`

use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Fullfold,
    Highlight, ImportSource, Patch, ScopeFilter,
};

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

fn load_data_uri(path: &Path) -> String {
    let bytes = fs::read(path)
        .unwrap_or_else(|e| panic!("无法读取宣发素材 {}: {e}", path.display()));
    let mime = match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "png" => "image/png",
        "webp" => "image/webp",
        _ => "image/jpeg",
    };
    format!("data:{mime};base64,{}", to_base64(&bytes))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out_dir = PathBuf::from(args.next().unwrap_or_else(|| "target/showcase-lib".into()));
    let assets_dir = PathBuf::from(args.next().unwrap_or_else(|| "assets/showcase".into()));

    if out_dir.exists() {
        fs::remove_dir_all(&out_dir).expect("清理旧演示库失败");
    }
    fs::create_dir_all(&out_dir).expect("创建演示库目录失败");

    let backend = Fullfold::open(&out_dir).expect("打开演示库失败");

    // ---------- 1. 创建独立剪藏文件夹 ----------
    let f_arch = backend
        .create_folder_in("架构与原理", None, ScopeFilter::Clips)
        .unwrap();
    let f_design = backend
        .create_folder_in("设计工程", None, ScopeFilter::Clips)
        .unwrap();
    let f_read = backend
        .create_folder_in("深度阅读", None, ScopeFilter::Clips)
        .unwrap();

    // ---------- 2. 创建独立图库文件夹 ----------
    let g_arch = backend
        .create_folder_in("建筑与光影", None, ScopeFilter::Gallery)
        .unwrap();
    let g_ui = backend
        .create_folder_in("界面灵感", None, ScopeFilter::Gallery)
        .unwrap();
    let g_coast = backend
        .create_folder_in("像素海岸", None, ScopeFilter::Gallery)
        .unwrap();

    let cover_arch = assets_dir.join("cover_architecture.jpg");
    let cover_ocean = assets_dir.join("cover_ocean_glass.jpg");
    let cover_typo = assets_dir.join("cover_typography_grid.jpg");
    let gal_arch = assets_dir.join("gallery_vertical_arch.jpg");
    let gal_bot = assets_dir.join("gallery_botanical.jpg");
    let gal_light = assets_dir.join("gallery_pixel_lighthouse.jpg");
    let gal_beach = PathBuf::from("docs/images/showcase-wallpaper.webp");

    // ---------- 3. 写入 4 篇高质量剪藏文章（最后写入的排在 AddedDesc 最前） ----------

    // 文章 4（排在列表第 4 位）
    let art4 = CapturePayload {
        video: None,
        videos: Vec::new(),
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://developer.apple.com/design/human-interface-guidelines/materials".into(),
            title: "Liquid Glass 材质指南：半透明侧栏与实体内容平面的平衡".into(),
            site: "developer.apple.com".into(),
            author: Some("Apple Design Team".into()),
            published_at: Some("2026-11-18".into()),
            excerpt: Some("让导航层轻盈下沉到系统毛玻璃，把 100% 对比度留给正文与图像本身。".into()),
            private_url: None,
        },
        images: vec![CaptureImage {
            url: "https://showcase.fullfold.local/cover_ocean_glass.jpg".into(),
            alt: "钴蓝海玻璃材质".into(),
            role: "cover".into(),
            data_base64: Some(load_data_uri(&cover_ocean)),
            author: None,
            source_url: None,
            ..Default::default()
        }],
        article: Some(CaptureArticle {
            markdown: concat!(
                "![钴蓝海玻璃材质](https://showcase.fullfold.local/cover_ocean_glass.jpg)\n\n",
                "## 材质应当服务于层级，而不是抢占注意力\n\n",
                "在桌面端知识工具里，半透明玻璃只适合用在**导航与工具铬条**上；一旦延伸到长文阅读或图库画布，背景杂色会立刻拉低文字可读性与图片色彩还原度。\n\n",
                "> 好的毛玻璃让窗口像一片浮在桌面上的清透冰片，既能感知背后的壁纸光线，又绝不干扰视线焦点。\n"
            )
            .into(),
            html: "<p>Liquid Glass 材质指南</p>".into(),
            ..Default::default()
        }),
        tags: vec!["液态玻璃".into(), "设计系统".into()],
        folders: vec![f_design.id.clone()],
        note: "侧栏单层低透明 + 全屏自动回退实色".into(),
        site_icon: None,
        author_avatar: None,
    };
    backend.save_capture(&art4, &mut |_| {}).unwrap();

    // 文章 3（排在列表第 3 位）
    let art3 = CapturePayload {
        video: None,
        videos: Vec::new(),
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://obsidian.md/clipper".into(),
            title: "活 DOM 提取 vs 裸 HTML：现代网页剪藏为何必须运行在真实标签页内".into(),
            site: "obsidian.md".into(),
            author: Some("Steph Ango".into()),
            published_at: Some("2026-11-26".into()),
            excerpt: Some("通过读取真实 getComputedStyle 与 styleSheets，根治隐藏折叠块、懒加载占位图与 Flex 断行问题。".into()),
            private_url: None,
        },
        images: vec![CaptureImage {
            url: "https://showcase.fullfold.local/cover_typography_grid.jpg".into(),
            alt: "瑞士网格排版".into(),
            role: "cover".into(),
            data_base64: Some(load_data_uri(&cover_typo)),
            author: None,
            source_url: None,
            ..Default::default()
        }],
        article: Some(CaptureArticle {
            markdown: concat!(
                "![瑞士网格排版](https://showcase.fullfold.local/cover_typography_grid.jpg)\n\n",
                "## 为什么只抓 `outerHTML` 不够用\n\n",
                "现代网页大量依赖 CSS Flexbox、Shadow DOM 与懒加载图片。如果仅把静态字符串交给无头解析器，原本在浏览器里隐藏的弹窗和 Flex 容器里的无效 `<br>` 会全部复活。\n\n",
                "| 维度 | 静态字符串解析 | 活 DOM + `defuddle/full` |\n",
                "| --- | --- | --- |\n",
                "| 隐藏/折叠节点 | 容易误抓 | 依据 `getComputedStyle` 精准剔除 |\n",
                "| 防盗链原图 | 容易 403 破图 | 浏览器会话内直拉并本地化 |\n",
                "| 移动端布局识别 | 缺失 `styleSheets` | 完整保留真实样式表规则 |\n"
            )
            .into(),
            html: "<p>活 DOM 提取</p>".into(),
            ..Default::default()
        }),
        tags: vec!["网页剪藏".into(), "Defuddle".into()],
        folders: vec![f_read.id.clone()],
        note: String::new(),
        site_icon: None,
        author_avatar: None,
    };
    backend.save_capture(&art3, &mut |_| {}).unwrap();

    // 文章 2（排在列表第 2 位）
    let art2 = CapturePayload {
        video: None,
        videos: Vec::new(),
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://quiet.md/blog/rust-gpui-craft".into(),
            title: "Rust + GPUI 120Hz 原生渲染管线：零 Electron 打造的本地知识工作区".into(),
            site: "quiet.md".into(),
            author: Some("Quiet Engineering".into()),
            published_at: Some("2026-12-01".into()),
            excerpt: Some("GPU 直接绘制文本、矢量图标与弹簧动效，让万级本地文档在 120Hz 屏幕上依然丝滑跟手。".into()),
            private_url: None,
        },
        images: vec![CaptureImage {
            url: "https://showcase.fullfold.local/gallery_vertical_arch.jpg".into(),
            alt: "极简建筑光影".into(),
            role: "cover".into(),
            data_base64: Some(load_data_uri(&gal_arch)),
            author: None,
            source_url: None,
            ..Default::default()
        }],
        article: Some(CaptureArticle {
            markdown: concat!(
                "![极简建筑光影](https://showcase.fullfold.local/gallery_vertical_arch.jpg)\n\n",
                "## 原生 GPU 渲染带来的响应阈值\n\n",
                "一块 120Hz 屏幕给每一帧的预算只有 **8.3 ms**。摆脱 WebView 与 DOM 桥接之后，启动、切换文件夹与全文检索都能压缩进几十毫秒。\n\n",
                "```rust\n",
                "let window_options = WindowOptions {\n",
                "    window_background: WindowBackgroundAppearance::Blurred,\n",
                "    use_display_p3: true,\n",
                "    ..Default::default()\n",
                "};\n",
                "```\n"
            )
            .into(),
            html: "<p>Rust + GPUI 120Hz</p>".into(),
            ..Default::default()
        }),
        tags: vec!["GPUI".into(), "Rust".into()],
        folders: vec![f_arch.id.clone()],
        note: String::new(),
        site_icon: None,
        author_avatar: None,
    };
    backend.save_capture(&art2, &mut |_| {}).unwrap();

    // 文章 1（首条主展示文章，带丰富排版、表格、代码块与 3 条 5 色划词高亮 + 批注！）
    let lead_md = concat!(
        "![建筑棱镜光影](https://showcase.fullfold.local/cover_architecture.jpg)\n\n",
        "## 从第一性原理重新思考个人知识库\n\n",
        "大多数稍后阅读工具把你的文章锁进私有云端数据库，一旦停止续费或原网页失效，几年攒下的划词与配图就会瞬间蒸发。**本地优先**（Local-First）给出了更本质的答案：每一篇剪藏都应该是磁盘上清晰可读的普通文件。\n\n",
        "> 好的工具应当安静而透明——软件只是文件夹上的透镜，数据永远属于你自己的硬盘。\n\n",
        "### 三条不可妥协的设计原则\n\n",
        "1. **零外链腐烂**：浏览器扩展在登录态内直拉原图并自动转码为 PNG 落盘，彻底免疫微信公众号、X 与知乎的防盗链。\n",
        "2. **零抖动划词批注**：在正文拖选文字时弹出悬浮双层胶囊，5 色高亮与批注实时写回 `item.json`，不挤压任何一行排版。\n",
        "3. **无痛流转到笔记**：通过本机 `quiet` CLI 一键把剪藏连同高亮批注与图片导出为原生 Quiet 富文本文档。\n\n",
        "| 存储项 | 本地文件名 | 作用 |\n",
        "| --- | --- | --- |\n",
        "| 正文内容 | `files/content.md` | 标准 Markdown，任何编辑器可直接打开 |\n",
        "| 离线快照 | `files/snapshot.html` | 清洗后的完整离线网页备份 |\n",
        "| 高亮与元数据 | `item.json` | 划词范围、颜色、批注、标签与来源 URL |\n\n",
        "```rust\n",
        "// 导出到 Quiet 富文本文档：自动拆分同行多图并暂存含空格路径\n",
        "let exp = backend.export_quiet_markdown(&item_id, true)?;\n",
        "quiet_cli::export_rich_doc(&quiet_bin, &exp.title, &exp.markdown, \"doc/00-inbox\", true)?;\n",
        "```\n"
    );

    let art1 = CapturePayload {
        video: None,
        videos: Vec::new(),
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://fullfold.dev/notes/first-principles-local-first".into(),
            title: "从第一性原理设计本地优先的网页剪藏与视觉图库".into(),
            site: "fullfold.dev".into(),
            author: Some("Fullstop".into()),
            published_at: Some("2026-12-04".into()),
            excerpt: Some("为什么每一篇剪藏都应当以纯文件落盘、如何兼顾三栏沉浸阅读与独立视觉图库，以及与 Quiet.md 的无痛联动。".into()),
            private_url: None,
        },
        images: vec![CaptureImage {
            url: "https://showcase.fullfold.local/cover_architecture.jpg".into(),
            alt: "建筑棱镜光影".into(),
            role: "cover".into(),
            data_base64: Some(load_data_uri(&cover_arch)),
            author: None,
            source_url: None,
            ..Default::default()
        }],
        article: Some(CaptureArticle {
            markdown: lead_md.into(),
            html: "<article><h1>从第一性原理设计本地优先的网页剪藏与视觉图库</h1></article>".into(),
            ..Default::default()
        }),
        tags: vec!["Local-First".into(), "GPUI".into(), "架构".into()],
        folders: vec![f_arch.id.clone()],
        note: "Fullfold 核心设计理念备忘".into(),
        site_icon: None,
        author_avatar: None,
    };
    let rep1 = backend.save_capture(&art1, &mut |_| {}).unwrap();
    let lead_id = rep1.items[0].clone();

    // 给主展示文章打上 3 条真实多色高亮与批注
    let highlights = vec![
        Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
            id: "hl_demo_1".into(),
            start: 0,
            end: 0,
            quote: "每一篇剪藏都应该是磁盘上清晰可读的普通文件".into(),
            color: "yellow".into(),
            note: "Local-First 的底线：卸载软件后数据零损失".into(),
            created_at: 1_796_398_000_000,
        },
        Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
            id: "hl_demo_2".into(),
            start: 0,
            end: 0,
            quote: "浏览器扩展在登录态内直拉原图并自动转码为 PNG 落盘".into(),
            color: "blue".into(),
            note: "反防盗链核心链路，彻底告别破图".into(),
            created_at: 1_796_398_100_000,
        },
        Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
            id: "hl_demo_3".into(),
            start: 0,
            end: 0,
            quote: "一键把剪藏连同高亮批注与图片导出为原生 Quiet 富文本文档".into(),
            color: "green".into(),
            note: "剪藏 → 消化 → Quiet 写作闭环".into(),
            created_at: 1_796_398_200_000,
        },
    ];
    backend
        .patch(
            &lead_id,
            &Patch {
                read: Some(true),
                favorite: Some(true),
                highlights: Some(highlights),
                ..Default::default()
            },
        )
        .unwrap();

    // ---------- 4. 导入 7 张不同比例的图库视觉素材 ----------
    let gallery_specs: Vec<(&Path, &str, Vec<&str>, &str, bool)> = vec![
        (&cover_ocean, "钴蓝海玻璃折射光影", vec!["蓝调", "玻璃质感"], &g_ui.id, true),
        (&gal_arch, "地中海白墙几何拱廊", vec!["建筑", "极简", "蓝调"], &g_arch.id, true),
        (&gal_light, "像素海岸白色灯塔", vec!["像素风", "蓝调"], &g_coast.id, true),
        (&gal_bot, "海滨植物与鹦鹉螺博物手绘", vec!["插画", "配色"], &g_ui.id, false),
        (&cover_typo, "瑞士现代主义几何网格构图", vec!["排版", "配色"], &g_ui.id, false),
        (&cover_arch, "阳极氧化铝与棱镜工作台", vec!["极简", "玻璃质感"], &g_arch.id, false),
        (&gal_beach, "冰川丝绒柔光渐层", vec!["极简", "蓝调", "配色"], &g_ui.id, true),
    ];

    for (path, title, tags, folder_id, fav) in gallery_specs {
        if !path.is_file() {
            continue;
        }
        let rep = backend
            .import(vec![ImportSource::Paths(vec![path.to_path_buf()])], &mut |_| {})
            .unwrap();
        if let Some(id) = rep.imported_ids.first() {
            let _ = backend.patch(
                id,
                &Patch {
                    title: Some(title.to_string()),
                    tags: Some(tags.into_iter().map(String::from).collect()),
                    folders: Some(vec![folder_id.to_string()]),
                    favorite: Some(fav),
                    ..Default::default()
                },
            );
        }
    }

    println!("SHOWCASE_LIB_READY {}", out_dir.display());
}
