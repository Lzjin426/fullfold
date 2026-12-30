//! Fullfold 性能基准：合成万级图文混合库 + 核心指标实测。
//!
//! 用法（release 运行，证据写入仓库外）：
//!   cargo run --release -p fullfold-core --example perf_bench -- gen <dir> --items 10000
//!   cargo run --release -p fullfold-core --example perf_bench -- core <dir> --json <out.json> --reps 20
//!   cargo run --release -p fullfold-core --example perf_bench -- warm-thumbs <dir> --json <out.json>
//!   cargo run --release -p fullfold-core --example perf_bench -- storage <dir> --json <out.json>
//!
//! 合成库结构与真实库一致：`YYYY/YYYY-MM/cap_*/item.json` + `files/`，图片为真实 JPEG，
//! 文章为真实 Markdown + 封面 + 标签/文件夹/划词高亮。生成器结束时删除索引，保证首次打开是冷启动。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Instant;

use chrono::{Duration, SecondsFormat, TimeZone, Utc};
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Filter, FolderId,
    Fullfold, ImportSource, ItemKind, ScopeFilter, Sort,
};
#[cfg(not(target_family = "wasm"))]
use fullfold_core::folder_import::{EagleImportOptions, FolderImportOptions, MigrationPhase};
#[cfg(not(target_family = "wasm"))]
use fullfold_core::library_export::LibraryExportOptions;
#[cfg(not(target_family = "wasm"))]
use fullfold_core::sync_manifest;
#[cfg(not(target_family = "wasm"))]
use std::sync::atomic::AtomicBool;
use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder, RgbImage};

// ---------- 小工具 ----------

fn arg_value(args: &[String], key: &str) -> Option<String> {
    args.iter()
        .position(|a| a == key)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn arg_usize(args: &[String], key: &str, default: usize) -> usize {
    arg_value(args, key)
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn percentile_ms(sorted: &[f64], pct: usize) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let ix = (sorted.len() * pct / 100).min(sorted.len() - 1);
    sorted[ix]
}

fn stats(samples: &mut Vec<f64>) -> (f64, f64, f64, f64) {
    samples.sort_by(f64::total_cmp);
    let avg = samples.iter().sum::<f64>() / samples.len() as f64;
    (
        percentile_ms(samples, 50),
        percentile_ms(samples, 95),
        *samples.last().unwrap(),
        avg,
    )
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[(self.next() % items.len() as u64) as usize]
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

fn now_rfc3339(ms: i64) -> String {
    Utc.timestamp_millis_opt(ms)
        .single()
        .expect("合法时间戳")
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

// ---------- 合成库生成 ----------

struct BaseImage {
    path: PathBuf,
    width: u32,
    height: u32,
    bytes: u64,
    colors: Vec<String>,
}

fn make_gradient(width: u32, height: u32, seed: u64) -> RgbImage {
    let mut rng = Rng(seed);
    let c1 = [
        (rng.next() % 220 + 20) as u8,
        (rng.next() % 220 + 20) as u8,
        (rng.next() % 220 + 20) as u8,
    ];
    let c2 = [
        (rng.next() % 200 + 40) as u8,
        (rng.next() % 200 + 40) as u8,
        (rng.next() % 200 + 40) as u8,
    ];
    let mut img = RgbImage::new(width, height);
    let (fx, fy) = (width as f32, height as f32);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let t = (x as f32 / fx * 0.65 + y as f32 / fy * 0.35).clamp(0.0, 1.0);
        let wave = ((x as f32 * 0.011 + seed as f32 * 0.0007).sin() * 0.05).clamp(-0.05, 0.05);
        let s = (t + wave).clamp(0.0, 1.0);
        *px = image::Rgb([
            (c1[0] as f32 * (1.0 - s) + c2[0] as f32 * s) as u8,
            (c1[1] as f32 * (1.0 - s) + c2[1] as f32 * s) as u8,
            (c1[2] as f32 * (1.0 - s) + c2[2] as f32 * s) as u8,
        ]);
    }
    img
}

fn encode_jpeg(img: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut out, 82);
    encoder
        .write_image(img.as_raw(), img.width(), img.height(), ExtendedColorType::Rgb8)
        .expect("JPEG 编码失败");
    out
}

fn make_base_images(dir: &Path, count: usize) -> Vec<BaseImage> {
    fs::create_dir_all(dir).expect("创建素材目录失败");
    let sizes = [
        (1600u32, 1000u32),
        (1000, 1600),
        (1440, 1080),
        (1080, 1440),
    ];
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let (w, h) = sizes[i % sizes.len()];
        let img = make_gradient(w, h, 0x5eed_0000 + i as u64);
        let bytes = encode_jpeg(&img);
        let path = dir.join(format!("base_{i:03}.jpg"));
        fs::write(&path, &bytes).expect("写入素材失败");
        // 主色板取渐变两端与中心附近像素。
        let colors = vec![
            hex(img.get_pixel(w / 8, h / 8).0),
            hex(img.get_pixel(w / 2, h / 2).0),
            hex(img.get_pixel(w * 7 / 8, h * 7 / 8).0),
        ];
        out.push(BaseImage {
            path,
            width: w,
            height: h,
            bytes: bytes.len() as u64,
            colors,
        });
    }
    out
}

fn link_or_copy(from: &Path, to: &Path) {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).expect("创建条目目录失败");
    }
    if fs::hard_link(from, to).is_err() {
        fs::copy(from, to).expect("复制素材失败");
    }
}

const CN_SENTENCES: &[&str] = &[
    "海边的日落把整片天空染成橘红色，风从礁石间穿过。",
    "这张照片记录了清晨薄雾里的城市天际线，远处的塔尖刚刚亮起。",
    "设计稿里的留白比装饰更重要，视觉重心应该落在内容本身。",
    "网页剪藏的价值在于把转瞬即逝的灵感留在本地，而不是交给云端。",
    "旅行途中经过的小巷有一家旧书店，木门上贴着褪色的海报。",
    "夜色中的霓虹灯倒映在湿漉漉的路面上，行人撑伞走过。",
    "这一节讨论了检索延迟与索引体积之间的取舍。",
    "图片瀑布流滚动时的帧率，取决于缩略图解码与布局的开销。",
    "山脊线在云层之上若隐若现，长焦镜头压缩了空间。",
    "把高亮和批注一起导出，才能保留阅读时的思考痕迹。",
];

const EN_SENTENCES: &[&str] = &[
    "The gallery keeps every visual reference close at hand.",
    "Search latency matters more than raw index size for everyday use.",
    "A quiet sunset over the harbour is the cover of this clipping.",
    "Local-first software should open instantly on a laptop.",
    "Thumbnail decoding dominates the first pass of a long scroll.",
    "Reading progress and highlights are stored next to the article.",
    "This paragraph exists to give the full-text index real content.",
    "Performance budgets are easier to defend when they are measured.",
];

/// 构造 Markdown 正文；在真实段落里留下几条划词高亮的字节偏移。
fn build_article(rng: &mut Rng, target_bytes: usize, index: usize) -> (String, Vec<serde_json::Value>, String) {
    let mut body = String::with_capacity(target_bytes + 1024);
    let mut highlights = Vec::new();
    let intro = format!(
        "关键词 海边日落 与 sunset gallery：这是第 {index} 篇用于性能基准的网页剪藏长文。\n\n"
    );
    body.push_str(&intro);
    let mut section = 0usize;
    while body.len() < target_bytes {
        section += 1;
        let heading = format!("## 第 {section} 节 · 阅读与检索 {section}\n\n");
        body.push_str(&heading);
        for s in 0..4 {
            let start = body.len();
            let (cn, en) = (rng.pick(CN_SENTENCES), rng.pick(EN_SENTENCES));
            let sentence = format!("{cn}{en}（段落 {section}-{s}，样本 {index}）");
            body.push_str(&sentence);
            if s == 1 && highlights.len() < 6 {
                let quote = sentence.clone();
                let color = ["yellow", "green", "blue", "pink"][highlights.len() % 4];
                let note = if highlights.len() % 2 == 0 {
                    "读到这里，记一笔。"
                } else {
                    ""
                };
                highlights.push(serde_json::json!({
                    "id": format!("hl_{index:05}_{}", highlights.len()),
                    "start": start,
                    "end": start + sentence.len(),
                    "quote": quote,
                    "color": color,
                    "note": note,
                    "created_at": 1_760_000_000_000i64 + index as i64,
                }));
            }
            body.push_str("\n\n");
        }
        body.push_str("- 列表项：索引、缩略图、封面与划词高亮都在本地。\n");
        body.push_str("- List item: local index, thumbnails and highlights.\n\n");
        body.push_str("> 引用：性能基准应当可复现，数字必须来自真实运行。\n\n");
        body.push_str("```rust\nfn open_library(path: &Path) -> Result<Fullfold> {\n    Fullfold::open(path)\n}\n```\n\n");
    }
    let title = format!("# 网页剪藏样本 {index:05} · sunset gallery\n\n");
    body.insert_str(0, &title);
    // 插入标题后整体后移，修正高亮偏移。
    let shift = title.len();
    for h in &mut highlights {
        let start = h["start"].as_u64().unwrap() as usize + shift;
        let end = h["end"].as_u64().unwrap() as usize + shift;
        h["start"] = serde_json::json!(start);
        h["end"] = serde_json::json!(end);
    }
    let excerpt = format!("第 {index} 篇基准剪藏：海边日落与图库检索的实测样本。");
    (body, highlights, excerpt)
}

fn article_html(title: &str, excerpt: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head>\
         <body><article><h1>{title}</h1><p>{excerpt}</p></article></body></html>"
    )
}

struct GenStats {
    images: usize,
    articles: usize,
    long_articles: usize,
    inline_images: usize,
    base_images: usize,
    image_bytes: u64,
    article_bytes: u64,
}

#[derive(Debug, Clone)]
struct GenConfig {
    images: usize,
    articles: usize,
    long_articles: usize,
    inline_images: usize,
    base_images: usize,
    legacy_shape: bool,
}

impl GenConfig {
    fn from_items(items: usize) -> Self {
        Self {
            images: items.div_ceil(2),
            articles: items / 2,
            long_articles: 0,
            inline_images: 0,
            base_images: 200,
            legacy_shape: true,
        }
    }
}

fn generate(root: &Path, config: &GenConfig, seed: u64) -> GenStats {
    let total = config.images + config.articles;
    assert!(total > 0, "gen 至少需要 1 张图片或 1 篇文章");
    assert!(config.long_articles <= config.articles, "--long-articles 不能超过 --articles");
    if root.exists() {
        fs::remove_dir_all(root).expect("清理旧合成库失败");
    }
    fs::create_dir_all(root).expect("创建合成库失败");
    let assets = root.join(".fullfold").join("perf-assets");
    let base_count = config.base_images.max(1);
    let bases = make_base_images(&assets, base_count);

    let backend = Fullfold::open(root).expect("打开合成库失败");
    let mut gallery_folders = Vec::new();
    for name in ["摄影", "城市", "自然", "旅行"] {
        gallery_folders.push(
            backend
                .create_folder_in(name, None, ScopeFilter::Gallery)
                .expect("创建图库文件夹失败")
                .id,
        );
    }
    let mut clip_folders = Vec::new();
    for name in ["技术", "设计", "阅读", "灵感"] {
        clip_folders.push(
            backend
                .create_folder_in(name, None, ScopeFilter::Clips)
                .expect("创建剪藏文件夹失败")
                .id,
        );
    }
    drop(backend);

    let gallery_tags = ["风景", "旅行", "城市", "人像", "夜景"];
    let clip_tags = ["技术", "设计", "阅读", "效率", "AI"];
    let base_ms = (Utc::now() - Duration::days(900)).timestamp_millis();
    let step_ms = ((1000.0 * 86_400_000.0) / total as f64) as i64;
    let mut rng = Rng(seed);
    let mut stats = GenStats {
        images: 0,
        articles: 0,
        long_articles: 0,
        inline_images: 0,
        base_images: base_count,
        image_bytes: 0,
        article_bytes: 0,
    };
    let mut used_images = 0usize;
    let mut used_articles = 0usize;
    let mut long_remaining = config.long_articles;

    for index in 0..total {
        let added = base_ms + (total as i64 - index as i64) * step_ms;
        // 索引 0 为最新图片（图库首项），索引 1 为最新文章（剪藏首项，阅读滚动实测用）；
        // 显式指定数量时，两类先交替占满较少一方，剩余位置由较多一方补齐。
        let is_article = if used_articles >= config.articles {
            false
        } else if used_images >= config.images {
            true
        } else {
            index % 2 == 1
        };
        if is_article {
            used_articles += 1;
        } else {
            used_images += 1;
        }
        let id = format!("cap_{index:026}");
        let added_dt = Utc.timestamp_millis_opt(added).single().unwrap();
        let dir = root
            .join(added_dt.format("%Y").to_string())
            .join(added_dt.format("%Y-%m").to_string())
            .join(&id);
        let files = dir.join("files");
        fs::create_dir_all(&files).expect("创建条目目录失败");
        let base = &bases[rng.below(bases.len())];
        let sha = format!("{:016x}{:016x}{:016x}{:016x}", rng.next(), rng.next(), rng.next(), rng.next());
        let favorite = index % 7 == 0;
        let status = if index % 23 == 0 {
            "inbox"
        } else if index % 41 == 0 {
            "archived"
        } else {
            "filed"
        };

        if is_article {
            let long = if config.legacy_shape {
                match index {
                    1 => 200 * 1024,
                    3 => 1024 * 1024,
                    5 | 7 => 200 * 1024,
                    9 | 11 | 13 => 50 * 1024,
                    _ => 3 * 1024 + rng.below(9 * 1024),
                }
            } else if long_remaining > 0 {
                long_remaining -= 1;
                stats.long_articles += 1;
                200 * 1024
            } else {
                3 * 1024 + rng.below(9 * 1024)
            };
            let (mut markdown, highlights, excerpt) = build_article(&mut rng, long, index);
            let cover_name = "files/cover.jpg";
            link_or_copy(&base.path, &files.join("cover.jpg"));
            let mut inline_json = Vec::new();
            for k in 0..config.inline_images {
                let inline_base = &bases[(index + k) % bases.len()];
                let rel = format!("files/inline/inline_{k}.jpg");
                link_or_copy(&inline_base.path, &files.join("inline").join(format!("inline_{k}.jpg")));
                markdown.push_str(&format!("\n\n![正文配图 {k}]({rel})\n"));
                inline_json.push(serde_json::json!({
                    "path": rel,
                    "width": inline_base.width,
                    "height": inline_base.height,
                }));
                stats.inline_images += 1;
            }
            fs::write(files.join("content.md"), markdown.as_bytes()).expect("写入正文失败");
            let title = format!("网页剪藏样本 {index:05} · 海边日落 sunset");
            fs::write(
                files.join("snapshot.html"),
                article_html(&title, &excerpt).as_bytes(),
            )
            .expect("写入快照失败");
            let reading_min = (markdown.len() / 500).max(1) as u32;
            let folder = if index % 10 == 0 {
                Vec::new()
            } else {
                vec![rng.pick(&clip_folders).clone()]
            };
            let tags = if index % 13 == 0 {
                Vec::new()
            } else {
                let mut t = vec![rng.pick(&clip_tags).to_string()];
                if index % 3 == 0 {
                    t.push(rng.pick(&clip_tags).to_string());
                }
                t
            };
            let json = serde_json::json!({
                "schema_version": 1,
                "id": id,
                "title": title,
                "note": if index % 11 == 0 { "海边日落，夏日旅行" } else { "" },
                "tags": tags,
                "folders": folder,
                "favorite": favorite,
                "kind": "article",
                "status": status,
                "added_at": now_rfc3339(added),
                "original_filename": "content.md",
                "ext": "md",
                "bytes": markdown.len(),
                "width": base.width,
                "height": base.height,
                "sha256": sha,
                "palette": base.colors,
                "source_path": null,
                "source_url": format!("https://bench.example.com/clip/{index:05}-sunset-gallery"),
                "author": format!("基准作者 {:02}", index % 20),
                "published_at": now_rfc3339(added - 3_600_000),
                "excerpt": excerpt,
                "reading_min": reading_min,
                "cover": cover_name,
                "inline_images": inline_json,
                "read": index % 4 == 0,
                "read_progress": if index % 4 == 0 { 0.6 } else { 0.0 },
                "highlights": highlights,
                "failed_images": [],
                "deleted_at": null,
            });
            fs::write(dir.join("item.json"), serde_json::to_vec(&json).unwrap()).expect("写入条目失败");
            stats.articles += 1;
            stats.article_bytes += markdown.len() as u64;
        } else {
            link_or_copy(&base.path, &files.join("original.jpg"));
            let mut tags = Vec::new();
            if index % 10 != 0 {
                tags.push(rng.pick(&gallery_tags).to_string());
                if index % 3 == 0 {
                    tags.push(rng.pick(&gallery_tags).to_string());
                }
            }
            let folder: Vec<FolderId> = if index % 10 == 0 {
                Vec::new()
            } else {
                vec![rng.pick(&gallery_folders).clone()]
            };
            let mut palette = base.colors.clone();
            if index % 8 == 0 {
                palette.push("#F25C3B".to_string());
            }
            let json = serde_json::json!({
                "schema_version": 1,
                "id": id,
                "title": format!("视觉素材 {index:05} · 海边 sunset"),
                "note": if index % 9 == 0 { "海边日落，配色参考" } else { "" },
                "tags": tags,
                "folders": folder,
                "favorite": favorite,
                "kind": "image",
                "status": status,
                "added_at": now_rfc3339(added),
                "original_filename": format!("photo_{index:05}.jpg"),
                "ext": "jpg",
                "bytes": base.bytes,
                "width": base.width,
                "height": base.height,
                "sha256": sha,
                "palette": palette,
                "source_path": files.join("original.jpg").display().to_string(),
                "source_url": null,
                "author": null,
                "published_at": null,
                "excerpt": null,
                "reading_min": 0,
                "cover": null,
                "read": index % 5 == 0,
                "read_progress": 0.0,
                "highlights": [],
                "failed_images": [],
                "deleted_at": null,
            });
            fs::write(dir.join("item.json"), serde_json::to_vec(&json).unwrap()).expect("写入条目失败");
            stats.images += 1;
            stats.image_bytes += base.bytes;
        }
    }

    fs::remove_dir_all(&assets).ok();
    // 生成器不留下索引：下一次打开即冷启动。
    for name in ["index.db", "index.db-wal", "index.db-shm"] {
        fs::remove_file(root.join(".fullfold").join(name)).ok();
    }
    fs::remove_dir_all(root.join(".fullfold").join("cache").join("thumbs")).ok();
    stats
}

// ---------- 指标 ----------

/// 深分页偏移：按当前实际可见条数取比例，并保证至少还能返回一整页。
fn deep_offset(total: usize, pct: usize) -> usize {
    if total <= 100 {
        0
    } else {
        (total * pct / 100).min(total - 100)
    }
}

fn query_specs(
    folders: &HashMap<String, String>,
    all_total: usize,
    gallery_total: usize,
) -> Vec<(&'static str, Filter, Sort, usize, usize)> {
    let f = Filter::default;
    let travel = folders.get("旅行").cloned().unwrap_or_default();
    let tech = folders.get("技术").cloned().unwrap_or_default();
    let deep_all = deep_offset(all_total, 77);
    let deep_all2 = deep_offset(all_total, 92);
    let deep_gallery = deep_offset(gallery_total, 92);
    vec![
        ("空筛选", f(), Sort::AddedDesc, 0, 100),
        (
            "中文两字 风景",
            Filter { text: "风景".into(), ..f() },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "中文四字 海边日落",
            Filter { text: "海边日落".into(), ..f() },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "英文 sunset",
            Filter { text: "sunset".into(), ..f() },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "英文 gallery + 剪藏",
            Filter {
                text: "gallery".into(),
                scope: Some(ScopeFilter::Clips),
                ..f()
            },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "类型 网页剪藏",
            Filter { scope: Some(ScopeFilter::Clips), ..f() },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "类型 图片",
            Filter { scope: Some(ScopeFilter::Gallery), ..f() },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "主色 #F25C3B",
            Filter { colors: vec!["#F25C3B".into()], ..f() },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "标签 AND 风景+旅行",
            Filter { tags: vec!["风景".into(), "旅行".into()], ..f() },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "文件夹 旅行 + 标签 城市",
            Filter { folders: vec![travel], tags: vec!["城市".into()], ..f() },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "文件夹 技术（剪藏）",
            Filter { folders: vec![tech], scope: Some(ScopeFilter::Clips), ..f() },
            Sort::AddedDesc,
            0,
            100,
        ),
        (
            "收藏筛选",
            Filter { favorite: true, ..f() },
            Sort::AddedDesc,
            0,
            100,
        ),
        ("标题排序", f(), Sort::TitleAsc, 0, 100),
        ("深分页 全库 77%", f(), Sort::AddedDesc, deep_all, 100),
        ("深分页 全库 92%", f(), Sort::AddedDesc, deep_all2, 100),
        (
            "深分页 图库 92%",
            Filter { scope: Some(ScopeFilter::Gallery), ..f() },
            Sort::AddedDesc,
            deep_gallery,
            100,
        ),
    ]
}

fn big_markdown(target_bytes: usize, index: usize) -> String {
    let mut rng = Rng(0xfeed_0000 + index as u64);
    let (body, _, _) = build_article(&mut rng, target_bytes, index);
    body
}

fn ingest_bench(backend: &Fullfold, images: usize) -> serde_json::Value {
    // 单篇 1MB 文章：走与本地桥完全相同的 save_capture 入库管线。
    let markdown = big_markdown(1000 * 1024, 900_001);
    let payload = CapturePayload {
        video: None,
        videos: Vec::new(),
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://bench.example.com/clip/ingest-1mb".into(),
            title: "入库基准 · 1MB 长文".into(),
            site: "bench.example.com".into(),
            author: Some("基准作者".into()),
            published_at: None,
            excerpt: Some("单篇 1MB 文章的入库耗时。".into()),
            private_url: None,
        },
        images: Vec::new(),
        article: Some(CaptureArticle {
            markdown: markdown.clone(),
            html: String::new(),
            text: String::new(),
            reading_min: 0,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        tags: vec!["阅读".into()],
        folders: Vec::new(),
        note: String::new(),
        site_icon: None,
        author_avatar: None,
    };
    let started = Instant::now();
    let report = backend
        .save_capture(&payload, &mut |_| {})
        .expect("1MB 文章入库失败");
    let article_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(report.accepted, 1, "1MB 文章应新增 1 条");

    // 批量图片：先编码好真实 JPEG，再一次性导入并同步生成缩略图。
    let mut prepared: Vec<(String, Vec<u8>)> = Vec::with_capacity(images);
    for i in 0..images {
        let img = make_gradient(1600, 1000, 0xb17c_0000 + i as u64);
        prepared.push((format!("bench_{i:03}.jpg"), encode_jpeg(&img)));
    }
    let sources: Vec<ImportSource> = prepared
        .into_iter()
        .map(|(filename, bytes)| ImportSource::Bytes { bytes, filename })
        .collect();
    let started = Instant::now();
    let import = backend
        .import(sources, &mut |_| {})
        .expect("批量图片入库失败");
    let import_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(import.imported, images, "批量图片应全部新增");

    let started = Instant::now();
    for id in &import.imported_ids {
        black_box(backend.thumbnail(id, 512).expect("生成缩略图失败"));
    }
    let thumb_ms = started.elapsed().as_secs_f64() * 1000.0;

    serde_json::json!({
        "article_1mb_ms": article_ms,
        "article_markdown_bytes": markdown.len(),
        "images": images,
        "image_import_ms": import_ms,
        "thumbnail_512_ms": thumb_ms,
        "total_ms": article_ms + import_ms + thumb_ms,
    })
}

fn cmd_gen(args: &[String]) {
    let root = PathBuf::from(args.get(1).expect("缺少库目录"));
    let explicit = args.iter().any(|arg| {
        arg == "--images"
            || arg == "--articles"
            || arg == "--long-articles"
            || arg == "--inline-images"
            || arg == "--base-images"
    });
    let config = if explicit {
        let images = arg_usize(args, "--images", 0);
        let articles = arg_usize(args, "--articles", 0);
        if images == 0 && articles == 0 {
            GenConfig::from_items(arg_usize(args, "--items", 10_000))
        } else {
            let long_articles = arg_usize(args, "--long-articles", 0).min(articles);
            let inline_images = arg_usize(args, "--inline-images", 0);
            let base_images = arg_usize(args, "--base-images", images.max(1).min(1000));
            GenConfig {
                images,
                articles,
                long_articles,
                inline_images,
                base_images,
                legacy_shape: false,
            }
        }
    } else {
        GenConfig::from_items(arg_usize(args, "--items", 10_000))
    };
    let items = config.images + config.articles;
    let started = Instant::now();
    let stats = generate(&root, &config, 0x5eed_1234);
    let elapsed = started.elapsed().as_secs_f64();
    let total_bytes: u64 = walk_bytes(&root);
    println!(
        "GEN items={} images={} articles={} long_articles={} inline_images={} base_images={} image_bytes={} article_bytes={} total_bytes={} elapsed={elapsed:.2}s root={}",
        items,
        stats.images,
        stats.articles,
        stats.long_articles,
        stats.inline_images,
        stats.base_images,
        stats.image_bytes,
        stats.article_bytes,
        total_bytes,
        root.display()
    );
    let out = serde_json::json!({
        "items": items,
        "images": stats.images,
        "articles": stats.articles,
        "long_articles": stats.long_articles,
        "inline_images": stats.inline_images,
        "base_images": stats.base_images,
        "image_bytes": stats.image_bytes,
        "article_bytes": stats.article_bytes,
        "total_bytes": total_bytes,
        "elapsed_s": elapsed,
        "root": root.display().to_string(),
    });
    let json_path = arg_value(args, "--json").map(PathBuf::from);
    if let Some(path) = json_path {
        fs::write(path, serde_json::to_string_pretty(&out).unwrap()).expect("写 JSON 失败");
    }
}

fn walk_bytes(root: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if let Ok(meta) = entry.metadata() {
                    if meta.is_dir() {
                        stack.push(path);
                    } else {
                        // 硬链接按链接各计一次：此值只用于观察库目录体积量级。
                        total += meta.len();
                    }
                }
            }
        }
    }
    total
}

fn cmd_core(args: &[String]) {
    let root = PathBuf::from(args.get(1).expect("缺少库目录"));
    let reps = arg_usize(args, "--reps", 20);
    let ingest_images = arg_usize(args, "--ingest-images", 50);
    let json_path = arg_value(args, "--json").map(PathBuf::from);

    let index_path = root.join(".fullfold").join("index.db");
    let cold_expected = !index_path.is_file();
    let started = Instant::now();
    let backend = Fullfold::open(&root).expect("打开库失败");
    let first_open_ms = started.elapsed().as_secs_f64() * 1000.0;
    let counts = backend.counts().expect("读取计数失败");
    let folders = backend.folders().expect("读取文件夹失败");
    let folder_map: HashMap<String, String> =
        folders.into_iter().map(|f| (f.name.clone(), f.id.clone())).collect();
    let total_items = counts.all;
    let all_total = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 1)
        .expect("统计全库可见条数失败")
        .total;
    let gallery_total = backend
        .query(
            &Filter { scope: Some(ScopeFilter::Gallery), ..Filter::default() },
            Sort::AddedDesc,
            0,
            1,
        )
        .expect("统计图库可见条数失败")
        .total;
    println!(
        "OPEN first={first_open_ms:.1}ms cold={cold_expected} items={total_items} inbox={} all={all_total} gallery={gallery_total}",
        counts.inbox
    );

    drop(backend);
    let started = Instant::now();
    let backend = Fullfold::open(&root).expect("二次打开库失败");
    let warm_open_ms = started.elapsed().as_secs_f64() * 1000.0;
    println!("OPEN warm={warm_open_ms:.1}ms");

    let mut results = Vec::new();
    for (name, filter, sort, offset, limit) in query_specs(&folder_map, all_total, gallery_total) {
        // 预热两次，再测 reps 次。
        for _ in 0..2 {
            black_box(backend.query(&filter, sort, offset, limit).expect("预热查询失败"));
        }
        let mut samples = Vec::with_capacity(reps);
        let mut total = 0;
        let mut returned = 0;
        for _ in 0..reps {
            let started = Instant::now();
            let page = backend.query(&filter, sort, offset, limit).expect("查询失败");
            total = page.total;
            returned = page.items.len();
            black_box(returned);
            samples.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        assert!(
            returned > 0,
            "查询「{name}」offset={offset} 返回 0 行，深分页越界"
        );
        let (p50, p95, max, avg) = stats(&mut samples);
        println!("QUERY {name:<22} offset={offset:<5} p50={p50:7.2}ms p95={p95:7.2}ms max={max:7.2}ms avg={avg:7.2}ms total={total} returned={returned}");
        results.push(serde_json::json!({
            "name": name,
            "p50_ms": p50,
            "p95_ms": p95,
            "max_ms": max,
            "avg_ms": avg,
            "runs": reps,
            "offset": offset,
            "limit": limit,
            "total": total,
            "returned": returned,
        }));
    }

    // 正文副表回填收尾：让后续 GUI 场景在完整索引上测，不把回填的 CPU/IO 混进滚动与内存。
    let backfill_started = Instant::now();
    let mut backfilled = 0usize;
    loop {
        let n = backend
            .backfill_body_step(200)
            .expect("正文副表回填失败");
        if n == 0 {
            break;
        }
        backfilled += n;
        black_box(n);
    }
    let backfill_total_ms = backfill_started.elapsed().as_secs_f64() * 1000.0;
    if backfilled > 0 {
        println!("BODY_BACKFILL indexed={backfilled} total={backfill_total_ms:.1}ms");
    }

    // 入库基准用独立临时库，避免影响主库计数与后续 GUI 场景。
    let ingest_dir = arg_value(args, "--ingest-dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("fullfold-perf-ingest-{}", std::process::id()))
        });
    if ingest_dir.exists() {
        fs::remove_dir_all(&ingest_dir).expect("清理旧入库基准库失败");
    }
    fs::create_dir_all(&ingest_dir).expect("创建入库基准库失败");
    let ingest_backend = Fullfold::open(&ingest_dir).expect("打开入库基准库失败");
    let ingest = ingest_bench(&ingest_backend, ingest_images);
    drop(ingest_backend);
    println!("INGEST {}", serde_json::to_string(&ingest).unwrap());
    fs::remove_dir_all(&ingest_dir).ok();
    let after = backend.counts().expect("读取计数失败");
    assert_eq!(after.all, total_items, "入库基准不应改动主库条目数");
    println!(
        "COUNT after_ingest_isolated={} (main before {total_items}, ingest dir removed)",
        after.all
    );

    let out = serde_json::json!({
        "items_before_ingest": total_items,
        "items_after_ingest": after.all,
        "ingest_library": ingest_dir.display().to_string(),
        "ingest_library_removed": !ingest_dir.exists(),
        "counts": {
            "all": counts.all,
            "inbox": counts.inbox,
            "archived": counts.archived,
            "favorite": counts.favorite,
            "uncategorized": counts.uncategorized,
            "highlighted": counts.highlighted,
        },
        "open": {
            "first_ms": first_open_ms,
            "first_was_cold": cold_expected,
            "warm_ms": warm_open_ms,
        },
        "queries": results,
        "body_backfill": {
            "indexed": backfilled,
            "total_ms": backfill_total_ms,
        },
        "ingest": ingest,
    });
    if let Some(path) = json_path {
        fs::write(path, serde_json::to_string_pretty(&out).unwrap()).expect("写 JSON 失败");
    }
}

fn cmd_warm_thumbs(args: &[String]) {
    let root = PathBuf::from(args.get(1).expect("缺少库目录"));
    let backend = Fullfold::open(&root).expect("打开库失败");
    let filter = Filter {
        scope: Some(ScopeFilter::Gallery),
        ..Filter::default()
    };
    let page = backend
        .query(&filter, Sort::AddedDesc, 0, 20_000)
        .expect("查询图片失败");
    let started = Instant::now();
    let mut n = 0usize;
    for item in &page.items {
        if item.kind == ItemKind::Image
            && backend.thumbnail(&item.id, 512).is_ok()
        {
            n += 1;
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    println!(
        "WARM_THUMBS images={n} elapsed={elapsed:.2}s avg={:.2}ms",
        elapsed * 1000.0 / n.max(1) as f64
    );
    let out = serde_json::json!({
        "images": n,
        "elapsed_s": elapsed,
        "avg_ms": elapsed * 1000.0 / n.max(1) as f64,
    });
    if let Some(path) = arg_value(args, "--json").map(PathBuf::from) {
        fs::write(path, serde_json::to_string_pretty(&out).unwrap()).expect("写 JSON 失败");
    }
}

fn cmd_body_backfill(args: &[String]) {
    let root = PathBuf::from(args.get(1).expect("缺少库目录"));
    let json_path = arg_value(args, "--json").map(PathBuf::from);
    let reps = arg_usize(args, "--reps", 20);
    let index_path = root.join(".fullfold").join("index.db");
    let wal_path = root.join(".fullfold").join("index.db-wal");

    // 模拟 P1 旧库：删掉正文副表、rowid 映射与回填标记，回填从零开始（不清则等同续跑到完成）。
    if args.iter().any(|a| a == "--reset") {
        let conn = rusqlite::Connection::open(&index_path).expect("打开索引失败");
        conn.execute_batch(
            "DROP TABLE IF EXISTS items_fts_body;
             DROP TABLE IF EXISTS body_rows;
             DELETE FROM meta WHERE key IN ('body_backfill_done', 'body_backfill_cursor');",
        )
        .expect("重置正文副表失败");
        drop(conn);
    }
    let file_bytes = |path: &Path| -> u64 { fs::metadata(path).map(|m| m.len()).unwrap_or(0) };
    let index_before = file_bytes(&index_path);

    let open_started = Instant::now();
    let backend = Fullfold::open(&root).expect("打开库失败");
    let open_ms = open_started.elapsed().as_secs_f64() * 1000.0;

    let started = Instant::now();
    let mut batches: Vec<f64> = Vec::new();
    let mut indexed = 0usize;
    let mut peak_wal = file_bytes(&wal_path);
    loop {
        let batch_started = Instant::now();
        let n = backend.backfill_body_step(200).expect("回填失败");
        if n == 0 {
            break;
        }
        indexed += n;
        batches.push(batch_started.elapsed().as_secs_f64() * 1000.0);
        peak_wal = peak_wal.max(file_bytes(&wal_path));
        black_box(n);
    }
    let backfill_ms = started.elapsed().as_secs_f64() * 1000.0;
    let mut sorted = batches.clone();
    let (batch_p50, batch_p95, batch_max, batch_avg) = if sorted.is_empty() {
        (0.0, 0.0, 0.0, 0.0)
    } else {
        stats(&mut sorted)
    };
    // 收尾 checkpoint 后再量体积，避免把 WAL 页重复计入。
    drop(backend);
    let index_after = file_bytes(&index_path);
    let wal_after = file_bytes(&wal_path);

    // 面板同款分组查询延迟：一个高频正文词（合成库里每篇都有）+ 一个低频词。
    let backend = Fullfold::open(&root).expect("重新打开库失败");
    let mut group_probes = Vec::new();
    for (name, text) in [
        ("body_hot", "用于性能基准"),
        ("body_mid", "段落 3-1"),
        ("miss", "珊瑚礁与海流"),
        ("title", "网页剪藏样本"),
    ] {
        for _ in 0..2 {
            black_box(
                backend
                    .search_groups(text, None, 24)
                    .expect("分组查询预热失败"),
            );
        }
        let mut samples = Vec::with_capacity(reps);
        let mut body_total = 0;
        let mut title_total = 0;
        for _ in 0..reps {
            let started = Instant::now();
            let groups = backend
                .search_groups(text, None, 24)
                .expect("分组查询失败");
            samples.push(started.elapsed().as_secs_f64() * 1000.0);
            body_total = groups.body_total;
            title_total = groups.title_total;
            black_box(&groups);
        }
        let (p50, p95, max, avg) = stats(&mut samples);
        println!(
            "SEARCH_GROUPS {name:<10} p50={p50:6.2}ms p95={p95:6.2}ms max={max:6.2}ms title_total={title_total} body_total={body_total}"
        );
        group_probes.push(serde_json::json!({
            "name": name,
            "text": text,
            "p50_ms": p50,
            "p95_ms": p95,
            "max_ms": max,
            "avg_ms": avg,
            "title_total": title_total,
            "body_total": body_total,
        }));
    }
    drop(backend);

    println!(
        "BODY_BACKFILL indexed={indexed} batches={} total={backfill_ms:.1}ms batch_p50={batch_p50:.1}ms batch_p95={batch_p95:.1}ms batch_max={batch_max:.1}ms index_before={index_before} index_after={index_after} peak_wal={peak_wal} wal_after={wal_after} open_ms={open_ms:.1}",
        batches.len()
    );
    let out = serde_json::json!({
        "indexed": indexed,
        "batches": batches.len(),
        "batch_ms": batches,
        "total_ms": backfill_ms,
        "batch_p50_ms": batch_p50,
        "batch_p95_ms": batch_p95,
        "batch_max_ms": batch_max,
        "batch_avg_ms": batch_avg,
        "open_ms": open_ms,
        "index_bytes_before": index_before,
        "index_bytes_after": index_after,
        "peak_wal_bytes": peak_wal,
        "wal_bytes_after": wal_after,
        "search_groups": group_probes,
    });
    if let Some(path) = json_path {
        fs::write(path, serde_json::to_string_pretty(&out).unwrap()).expect("写 JSON 失败");
    }
}

// ---------- 存储与回收站基准 ----------

/// 单个条目目录：目录名即条目 ID，字节数含 `files/` 与 `item.json`。
struct ItemDir {
    path: PathBuf,
    id: String,
    bytes: u64,
}

fn file_bytes(path: &Path) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn dir_bytes(path: &Path) -> (u64, usize) {
    let mut bytes = 0u64;
    let mut files = 0usize;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(path);
            } else {
                bytes += meta.len();
                files += 1;
            }
        }
    }
    (bytes, files)
}

/// 扫描库内条目目录（含 `item.json` 的目录；`skip_meta` 时跳过 `.fullfold`）。
fn scan_item_dirs(root: &Path, skip_meta: bool) -> Vec<ItemDir> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        let mut has_item = false;
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                if skip_meta && path.file_name().is_some_and(|n| n == ".fullfold") {
                    continue;
                }
                stack.push(path);
            } else if path.file_name().is_some_and(|n| n == "item.json") {
                has_item = true;
            }
        }
        if has_item {
            let (bytes, _) = dir_bytes(&dir);
            out.push(ItemDir {
                id: dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                path: dir,
                bytes,
            });
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// 合成 Quiet 外部仓库：`.assets/` 下 1,000 张非正方形图片（8 张基础图硬链接复用），
/// 文档按 25 张/篇引用全部图片。返回（图片数，文档数）。
fn make_quiet_repo(dir: &Path, images: usize) -> (usize, usize) {
    if dir.exists() {
        fs::remove_dir_all(dir).expect("清理旧 Quiet 仓库失败");
    }
    let assets = dir.join(".assets");
    fs::create_dir_all(&assets).expect("创建 Quiet 资产目录失败");
    let bases_dir = dir.join(".bases");
    fs::create_dir_all(&bases_dir).expect("创建 Quiet 基础素材目录失败");
    let mut bases = Vec::new();
    for i in 0..8usize {
        let (w, h) = if i % 2 == 0 { (640u32, 400u32) } else { (400u32, 640u32) };
        let img = make_gradient(w, h, 0x0b1e_0000 + i as u64);
        let bytes = encode_jpeg(&img);
        let path = bases_dir.join(format!("base_{i}.jpg"));
        fs::write(&path, &bytes).expect("写入 Quiet 基础素材失败");
        bases.push(path);
    }
    for i in 0..images {
        link_or_copy(&bases[i % bases.len()], &assets.join(format!("img_{i:04}.jpg")));
    }
    let per = 25usize;
    let docs = images.div_ceil(per);
    for d in 0..docs {
        let mut body = format!("# Quiet 基准文档 {d:03}\n\n");
        for k in 0..per {
            let ix = d * per + k;
            if ix >= images {
                break;
            }
            body.push_str(&format!("![样图 {ix}](.assets/img_{ix:04}.jpg)\n\n"));
        }
        fs::write(dir.join(format!("doc_{d:03}.md")), body).expect("写入 Quiet 文档失败");
    }
    (images, docs)
}

fn quiet_bench(dir: &Path, images: usize) -> serde_json::Value {
    let (images, docs) = make_quiet_repo(dir, images);
    let cache = dir.with_file_name("quiet-scan-cache.json");
    fs::remove_file(&cache).ok();

    let started = Instant::now();
    let cold = fullfold_core::quiet_gallery::scan(dir, Some(&cache)).expect("Quiet 冷扫描失败");
    let cold_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(cold.gallery.total_images, images, "Quiet 扫描应收齐全部图片");
    assert!(!cold.stats.cache_loaded, "首扫不应命中缓存");
    assert_eq!(cold.stats.docs_parsed, docs, "首扫应解析全部文档");

    let started = Instant::now();
    let warm = fullfold_core::quiet_gallery::scan(dir, Some(&cache)).expect("Quiet 增量扫描失败");
    let warm_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert!(warm.stats.cache_loaded, "第二次扫描应命中增量缓存");
    assert_eq!(warm.stats.docs_parsed, 0, "增量扫描不应重新解析未变文档");
    assert_eq!(warm.gallery.total_images, images);

    // 宽高解析吞吐：与阅读器/信息栏取尺寸同一 API（只读文件头）。
    let started = Instant::now();
    let mut dim_ok = 0usize;
    for i in 0..images {
        let path = dir.join(".assets").join(format!("img_{i:04}.jpg"));
        if image::image_dimensions(&path).is_ok() {
            dim_ok += 1;
        }
    }
    let dim_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(dim_ok, images, "所有 Quiet 资产都应解析出宽高");

    println!(
        "QUIET images={images} docs={docs} cold={cold_ms:.1}ms warm={warm_ms:.1}ms dim_total={dim_ms:.1}ms dim_per={:.1}us",
        dim_ms * 1000.0 / images.max(1) as f64
    );
    serde_json::json!({
        "repo": dir.display().to_string(),
        "images": images,
        "docs": docs,
        "total_images": warm.gallery.total_images,
        "uncategorized": warm.gallery.uncategorized.len(),
        "cold_ms": cold_ms,
        "warm_ms": warm_ms,
        "cold_docs_parsed": cold.stats.docs_parsed,
        "warm_docs_parsed": warm.stats.docs_parsed,
        "dim_images": dim_ok,
        "dim_total_ms": dim_ms,
        "dim_per_image_us": dim_ms * 1000.0 / images.max(1) as f64,
        "dim_images_per_s": images as f64 / (dim_ms / 1000.0).max(1e-9),
    })
}

/// 隔离库里的回收站闭环：移入不释放磁盘 → 清空真释放 → 无孤儿文件 → 缩略图缓存可清空重建。
fn trash_bench(dir: &Path, images: usize, articles: usize) -> serde_json::Value {
    if dir.exists() {
        fs::remove_dir_all(dir).expect("清理旧回收站基准库失败");
    }
    fs::create_dir_all(dir).expect("创建回收站基准库失败");
    let backend = Fullfold::open(dir).expect("打开回收站基准库失败");

    // 文章：走与本地桥一致的 save_capture 管线。
    let mut rng = Rng(0x7a5e_0000);
    let mut created: Vec<String> = Vec::new();
    for i in 0..articles {
        let (markdown, _, excerpt) = build_article(&mut rng, 40 * 1024, 700_000 + i);
        let payload = CapturePayload {
            video: None,
            videos: Vec::new(),
            refresh: false,
            kind: CaptureKind::Article,
            source: CaptureSource {
                url: format!("https://bench.example.com/clip/trash-{i}"),
                title: format!("回收站基准文章 {i}"),
                site: "bench.example.com".into(),
                author: Some("基准作者".into()),
                published_at: None,
                excerpt: Some(excerpt),
                private_url: None,
            },
            images: Vec::new(),
            article: Some(CaptureArticle {
                markdown,
                html: String::new(),
                text: String::new(),
                reading_min: 0,
                template: None,
                chat: None,
                ..CaptureArticle::default()
            }),
            tags: Vec::new(),
            folders: Vec::new(),
            note: String::new(),
            site_icon: None,
            author_avatar: None,
        };
        let report = backend.save_capture(&payload, &mut |_| {}).expect("回收站文章入库失败");
        created.extend(report.items);
    }

    // 图片：真实 JPEG，走 import 管线。
    let mut sources = Vec::with_capacity(images);
    for i in 0..images {
        let img = make_gradient(1200, 800, 0x7b1c_0000 + i as u64);
        sources.push(ImportSource::Bytes {
            bytes: encode_jpeg(&img),
            filename: format!("trash_{i:02}.jpg"),
        });
    }
    let import = backend.import(sources, &mut |_| {}).expect("回收站图片入库失败");
    created.extend(import.imported_ids.iter().cloned());
    for id in &import.imported_ids {
        black_box(backend.thumbnail(id, 512).expect("回收站缩略图失败"));
    }
    assert_eq!(created.len(), articles + images, "回收站基准条目数不符");

    let before: HashMap<String, u64> = scan_item_dirs(dir, true)
        .into_iter()
        .map(|d| (d.id, d.bytes))
        .collect();
    let before_total: u64 = before.values().sum();
    let (thumbs_bytes_before, thumbs_files) =
        dir_bytes(&dir.join(".fullfold").join("cache").join("thumbs"));
    let index_before = file_bytes(&dir.join(".fullfold").join("index.db"));

    // 删除一半：前半批文章 + 前半批图片（文章有 cover/正文/快照多文件，图片是单文件）。
    let mut deleted: Vec<String> = created.iter().take(articles / 2).cloned().collect();
    deleted.extend(created.iter().skip(articles).take(images / 2).cloned());
    let kept: Vec<String> = created
        .iter()
        .filter(|id| !deleted.contains(id))
        .cloned()
        .collect();
    let deleted_bytes: u64 = deleted.iter().map(|id| before[id]).sum();

    backend.trash(&deleted).expect("移入回收站失败");
    let kept_after_trash: u64 = scan_item_dirs(dir, true)
        .into_iter()
        .filter(|d| kept.contains(&d.id))
        .map(|d| d.bytes)
        .sum();
    let kept_before_trash: u64 = kept.iter().map(|id| before[id]).sum();
    let (trash_bytes, trash_files) = dir_bytes(&dir.join(".fullfold").join("trash"));

    let purged = backend.empty_trash().expect("清空回收站失败");
    assert_eq!(purged.len(), deleted.len(), "清空回收站条数不符");
    drop(backend);

    let backend = Fullfold::open(dir).expect("重新打开回收站基准库失败");
    let counts_after = backend.counts().expect("读取回收站基准库计数失败").all;
    let lookup_err = deleted.iter().all(|id| backend.item(id).is_err());

    let remaining = scan_item_dirs(dir, true);
    let remaining_total: u64 = remaining.iter().map(|d| d.bytes).sum();
    let deleted_set: HashSet<&str> = deleted.iter().map(String::as_str).collect();
    let mut orphan_files = 0usize;
    let mut deleted_dirs_present = 0usize;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(walk) = stack.pop() {
        let Ok(entries) = fs::read_dir(&walk) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                if path.file_name().is_some_and(|n| deleted_set.contains(n.to_string_lossy().as_ref())) {
                    deleted_dirs_present += 1;
                }
                stack.push(path);
            } else {
                let hit = path
                    .components()
                    .any(|c| deleted_set.contains(c.as_os_str().to_string_lossy().as_ref()));
                if hit {
                    orphan_files += 1;
                }
            }
        }
    }
    let (_, trash_after_files) = dir_bytes(&dir.join(".fullfold").join("trash"));
    assert_eq!(orphan_files, 0, "回收站清空后仍有孤儿文件：{orphan_files}");
    assert_eq!(deleted_dirs_present, 0, "删除条目的目录仍然存在：{deleted_dirs_present}");
    assert_eq!(trash_after_files, 0, "回收站目录未清空：{trash_after_files} 个文件");
    assert!(counts_after == kept.len(), "清空后条目数 {} != 保留 {}", counts_after, kept.len());
    assert!(lookup_err, "已删除条目仍能在索引中查到");
    let reclaimed_bytes = before_total.saturating_sub(remaining_total);
    let reclaim_ratio = reclaimed_bytes as f64 / deleted_bytes.max(1) as f64;

    // 缩略图缓存清理：整目录可删重建（红线只要求可删重建，不要求按条目回收）。
    let thumbs_dir = dir.join(".fullfold").join("cache").join("thumbs");
    let (thumb_cleanup_freed, _) = dir_bytes(&thumbs_dir);
    fs::remove_dir_all(&thumbs_dir).ok();
    let thumb_rebuild_ok = remaining
        .iter()
        .find(|d| import.imported_ids.iter().any(|i| i == &d.id))
        .map(|d| {
            backend
                .thumbnail(&d.id, 512)
                .map(|p| p.is_file())
                .unwrap_or(false)
        })
        .unwrap_or(false);
    drop(backend);

    println!(
        "TRASH created={} deleted={} kept={} deleted_bytes={} reclaimed={} ratio={:.3} trash_left={} orphan_files={} thumb_freed={} rebuild_ok={}",
        created.len(),
        deleted.len(),
        kept.len(),
        deleted_bytes,
        reclaimed_bytes,
        reclaim_ratio,
        trash_after_files,
        orphan_files,
        thumb_cleanup_freed,
        thumb_rebuild_ok
    );
    serde_json::json!({
        "library": dir.display().to_string(),
        "items_created": created.len(),
        "items_deleted": deleted.len(),
        "items_remaining": remaining.len(),
        "bytes_before": before_total,
        "deleted_item_bytes": deleted_bytes,
        "trash_bytes": trash_bytes,
        "trash_files": trash_files,
        "reclaimed_bytes": reclaimed_bytes,
        "reclaim_ratio": reclaim_ratio,
        "trash_move_only": kept_after_trash == kept_before_trash,
        "orphan_files": orphan_files,
        "deleted_dirs_present": deleted_dirs_present,
        "trash_left_files": trash_after_files,
        "counts_after": counts_after,
        "deleted_lookup_err": lookup_err,
        "index_bytes_before": index_before,
        "thumbs_files": thumbs_files,
        "thumbs_bytes": thumbs_bytes_before,
        "thumb_cleanup_freed_bytes": thumb_cleanup_freed,
        "thumb_cleanup_ratio": thumb_cleanup_freed as f64 / thumbs_bytes_before.max(1) as f64,
        "thumb_rebuild_ok": thumb_rebuild_ok,
    })
}

fn search_group_probes(backend: &Fullfold, reps: usize) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for (name, text) in [("中文 1 字", "景"), ("中文 2 字", "风景")] {
        for _ in 0..2 {
            black_box(backend.search_groups(text, None, 24).expect("短词分组查询预热失败"));
        }
        let mut samples = Vec::with_capacity(reps);
        let mut title_total = 0usize;
        let mut body_total = 0usize;
        for _ in 0..reps {
            let started = Instant::now();
            let groups = backend.search_groups(text, None, 24).expect("短词分组查询失败");
            samples.push(started.elapsed().as_secs_f64() * 1000.0);
            title_total = groups.title_total;
            body_total = groups.body_total;
            black_box(&groups);
        }
        let (p50, p95, max, avg) = stats(&mut samples);
        println!(
            "SEARCH_GROUPS {name} text={text} p50={p50:.2}ms p95={p95:.2}ms max={max:.2}ms title_total={title_total} body_total={body_total}"
        );
        out.push(serde_json::json!({
            "name": name,
            "text": text,
            "p50_ms": p50,
            "p95_ms": p95,
            "max_ms": max,
            "avg_ms": avg,
            "runs": reps,
            "title_total": title_total,
            "body_total": body_total,
        }));
    }
    out
}

fn cmd_storage(args: &[String]) {
    let root = PathBuf::from(args.get(1).expect("缺少库目录"));
    let reps = arg_usize(args, "--reps", 20);
    let quiet_images = arg_usize(args, "--quiet-images", 1000);
    let quiet_dir = arg_value(args, "--quiet-dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("fullfold-perf-quiet-{}", std::process::id()))
        });
    let trash_dir = arg_value(args, "--trash-dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("fullfold-perf-trash-{}", std::process::id()))
        });
    let json_path = arg_value(args, "--json").map(PathBuf::from);

    // 1) 打开主库（热启动）：确认/预热 512px 缩略图，再跑 1–2 字中文分组查询。
    let backend = Fullfold::open(&root).expect("打开库失败");
    let warm_started = Instant::now();
    let gallery = backend
        .query(
            &Filter { scope: Some(ScopeFilter::Gallery), ..Filter::default() },
            Sort::AddedDesc,
            0,
            20_000,
        )
        .expect("查询图片失败");
    let mut warmed = 0usize;
    for item in &gallery.items {
        if item.kind == ItemKind::Image && backend.thumbnail(&item.id, 512).is_ok() {
            warmed += 1;
        }
    }
    let warm_ms = warm_started.elapsed().as_secs_f64() * 1000.0;
    let search_groups = search_group_probes(&backend, reps);
    let counts = backend.counts().expect("读取计数失败");
    drop(backend);

    // 2) 磁盘占用：关库后量（WAL 已随关闭 checkpoint）。
    let dirs = scan_item_dirs(&root, true);
    let mut files_bytes = 0u64;
    let mut item_json_bytes = 0u64;
    for dir in &dirs {
        let json = file_bytes(&dir.path.join("item.json"));
        item_json_bytes += json;
        files_bytes += dir.bytes.saturating_sub(json);
    }
    let raw_bytes = files_bytes + item_json_bytes;
    let meta = root.join(".fullfold");
    let index_main = file_bytes(&meta.join("index.db"));
    let index_wal = file_bytes(&meta.join("index.db-wal"));
    let index_bytes = index_main + index_wal;
    let index_ratio = index_bytes as f64 / raw_bytes.max(1) as f64;
    let (thumbs_bytes, thumbs_files) = dir_bytes(&meta.join("cache").join("thumbs"));
    let thumb_avg_kb = thumbs_bytes as f64 / 1024.0 / thumbs_files.max(1) as f64;
    println!(
        "STORAGE items={} files_bytes={} item_json_bytes={} raw_bytes={} index_bytes={} (main={index_main} wal={index_wal}) ratio={index_ratio:.3} thumbs_files={thumbs_files} thumbs_bytes={thumbs_bytes} thumb_avg_kb={thumb_avg_kb:.1} warm_ms={warm_ms:.1}",
        counts.all,
        files_bytes,
        item_json_bytes,
        raw_bytes,
        index_bytes,
    );

    // 3) Quiet 外部图库轻量扫描 + 宽高解析吞吐。
    let quiet = quiet_bench(&quiet_dir, quiet_images);

    // 4) 回收站闭环（隔离库，绝不碰主库）。
    let trash = trash_bench(&trash_dir, 12, 6);

    let out = serde_json::json!({
        "library": root.display().to_string(),
        "items": counts.all,
        "raw": {
            "total_bytes": raw_bytes,
            "files_bytes": files_bytes,
            "item_json_bytes": item_json_bytes,
            "items": dirs.len(),
        },
        "index": {
            "bytes": index_bytes,
            "main_bytes": index_main,
            "wal_bytes": index_wal,
            "ratio": index_ratio,
        },
        "thumbs": {
            "count": thumbs_files,
            "bytes": thumbs_bytes,
            "avg_kb": thumb_avg_kb,
            "warm_ms": warm_ms,
            "warmed": warmed,
        },
        "search_groups": search_groups,
        "quiet": quiet,
        "trash": trash,
    });
    if let Some(path) = json_path {
        fs::write(path, serde_json::to_string_pretty(&out).unwrap()).expect("写 JSON 失败");
    }
}

// ---------- 迁移 / 导出 / 滚动新基准（文档 3.4） ----------

#[cfg(windows)]
fn peak_rss_bytes() -> Option<u64> {
    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    #[link(name = "psapi")]
    unsafe extern "system" {
        fn GetProcessMemoryInfo(
            process: *mut core::ffi::c_void,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut core::ffi::c_void;
    }
    let mut counters: ProcessMemoryCounters = unsafe { std::mem::zeroed() };
    counters.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    (ok != 0).then_some(counters.peak_working_set_size as u64)
}

#[cfg(target_os = "linux")]
fn peak_rss_bytes() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            let kb = rest.split_whitespace().next()?.parse::<u64>().ok()?;
            return Some(kb * 1024);
        }
    }
    None
}

#[cfg(not(any(windows, target_os = "linux")))]
fn peak_rss_bytes() -> Option<u64> {
    None
}

fn rss_mb(bytes: Option<u64>) -> Option<f64> {
    bytes.map(|b| b as f64 / (1024.0 * 1024.0))
}

#[cfg(not(target_family = "wasm"))]
fn generate_folder_fixture(source: &Path, count: usize) -> usize {
    if source.exists() {
        fs::remove_dir_all(source).expect("清理旧导入源失败");
    }
    let shards = ["旅行/日本/京都", "设计/海报", "自然/山脉/雪线", "城市/夜景"];
    let mut created = 0usize;
    for i in 0..count {
        let shard = shards[i % shards.len()];
        let dir = source.join(shard);
        fs::create_dir_all(&dir).expect("创建导入源目录失败");
        let img = make_gradient(160, 120, 0xf01d_0000 + i as u64);
        let bytes = encode_jpeg(&img);
        fs::write(dir.join(format!("素材_{i:05}.jpg")), bytes).expect("写入导入源文件失败");
        created += 1;
    }
    created
}

#[cfg(not(target_family = "wasm"))]
fn cmd_folder_import(args: &[String]) {
    let work = PathBuf::from(args.get(1).expect("缺少工作目录"));
    let count = arg_usize(args, "--count", arg_usize(args, "--items", 1000));
    let json_path = arg_value(args, "--json").map(PathBuf::from);
    let source = arg_value(args, "--source")
        .map(PathBuf::from)
        .unwrap_or_else(|| work.join("source"));
    let fixture_ms = if arg_value(args, "--source").is_some() {
        0.0
    } else {
        let started = Instant::now();
        let n = generate_folder_fixture(&source, count);
        assert_eq!(n, count);
        started.elapsed().as_secs_f64() * 1000.0
    };
    let library = arg_value(args, "--library")
        .map(PathBuf::from)
        .unwrap_or_else(|| work.join("library"));
    if library.exists() {
        fs::remove_dir_all(&library).expect("清理旧导入基准库失败");
    }
    fs::create_dir_all(&library).expect("创建导入基准库失败");
    let backend = Fullfold::open(&library).expect("打开导入基准库失败");
    let cancel = AtomicBool::new(false);

    let started = Instant::now();
    let scan = backend
        .scan_folder_import(&source, &cancel, &mut |_| {})
        .expect("文件夹导入预检失败");
    let scan_ms = started.elapsed().as_secs_f64() * 1000.0;

    let started = Instant::now();
    let mut last_phase = MigrationPhase::Scanning;
    let report = backend
        .import_folder_tree(&FolderImportOptions::new(&source), &cancel, &mut |p| {
            last_phase = p.phase;
        })
        .expect("文件夹批量导入失败");
    let import_ms = started.elapsed().as_secs_f64() * 1000.0;
    let peak = peak_rss_bytes();
    assert!(!report.canceled);
    assert_eq!(report.imported, scan.media_files, "预检与导入数量不一致");
    assert_eq!(last_phase, MigrationPhase::Done);
    drop(backend);

    let mb = rss_mb(peak);
    println!(
        "FOLDER_IMPORT files={} fixture_ms={fixture_ms:.1} scan_ms={scan_ms:.1} import_ms={import_ms:.1} per_file_ms={:.2} imported={} duplicate={} failed={} folders={} rss_mb={:.1}",
        count,
        import_ms / report.imported.max(1) as f64,
        report.imported,
        report.skipped_duplicates,
        report.failed,
        report.folders_created,
        mb.unwrap_or(0.0)
    );
    let out = serde_json::json!({
        "files": count,
        "fixture_ms": fixture_ms,
        "scan_ms": scan_ms,
        "import_ms": import_ms,
        "per_file_ms": import_ms / report.imported.max(1) as f64,
        "imported": report.imported,
        "skipped_duplicates": report.skipped_duplicates,
        "failed": report.failed,
        "folders_created": report.folders_created,
        "peak_rss_bytes": peak,
        "peak_rss_mb": mb,
    });
    if let Some(path) = json_path {
        fs::write(path, serde_json::to_string_pretty(&out).unwrap()).expect("写 JSON 失败");
    }
}

#[cfg(not(target_family = "wasm"))]
fn generate_eagle_fixture(root: &Path, count: usize) -> usize {
    if root.exists() {
        fs::remove_dir_all(root).expect("清理旧 Eagle 样本失败");
    }
    fs::create_dir_all(root.join("images")).expect("创建 Eagle 样本目录失败");
    let folders: Vec<serde_json::Value> = (0..12)
        .map(|i| {
            let children: Vec<serde_json::Value> = (0..3)
                .map(|j| {
                    serde_json::json!({
                        "id": format!("F_{i}_{j}"),
                        "name": format!("目录 {i}-{j}"),
                        "children": []
                    })
                })
                .collect();
            serde_json::json!({
                "id": format!("F_{i}"),
                "name": format!("分类 {i}"),
                "children": children,
                "password": ""
            })
        })
        .collect();
    fs::write(
        root.join("metadata.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "applicationVersion": "4.0.0",
            "folders": folders
        }))
        .unwrap(),
    )
    .expect("写入 Eagle 根元数据失败");
    let tags = ["旅行", "设计", "摄影", "夜景", "素材"];
    let mut created = 0usize;
    for i in 0..count {
        let id = format!("ID{i:06}");
        let dir = root.join("images").join(format!("{id}.info"));
        fs::create_dir_all(&dir).expect("创建 Eagle 条目目录失败");
        let img = make_gradient(160, 120, 0xea91_0000u64.wrapping_add(i as u64));
        let bytes = encode_jpeg(&img);
        let name = format!("素材_{i:05}");
        fs::write(dir.join(format!("{name}.jpg")), &bytes).expect("写入 Eagle 原图失败");
        fs::write(dir.join(format!("{name}_thumbnail.jpg")), &bytes).expect("写入 Eagle 缩略图失败");
        let metadata = serde_json::json!({
            "id": id,
            "name": name,
            "ext": "jpg",
            "width": 160,
            "height": 120,
            "tags": [tags[i % tags.len()]],
            "folders": [format!("F_{}_{}", i % 12, i % 3)],
            "annotation": if i % 5 == 0 { "迁移基准备注" } else { "" },
            "url": format!("https://bench.example.com/eagle/{i:06}"),
            "star": (i % 5) as u8 + 1,
            "isDeleted": false
        });
        fs::write(
            dir.join("metadata.json"),
            serde_json::to_vec_pretty(&metadata).unwrap(),
        )
        .expect("写入 Eagle 元数据失败");
        created += 1;
    }
    created
}

#[cfg(not(target_family = "wasm"))]
fn cmd_eagle_import(args: &[String]) {
    let work = PathBuf::from(args.get(1).expect("缺少工作目录"));
    let count = arg_usize(args, "--count", arg_usize(args, "--items", 1000));
    let json_path = arg_value(args, "--json").map(PathBuf::from);
    let source = arg_value(args, "--source")
        .map(PathBuf::from)
        .unwrap_or_else(|| work.join("EagleBench.library"));
    let fixture_ms = if arg_value(args, "--source").is_some() {
        0.0
    } else {
        let started = Instant::now();
        assert_eq!(generate_eagle_fixture(&source, count), count);
        started.elapsed().as_secs_f64() * 1000.0
    };
    let library = arg_value(args, "--library")
        .map(PathBuf::from)
        .unwrap_or_else(|| work.join("eagle-library"));
    if library.exists() {
        fs::remove_dir_all(&library).expect("清理旧 Eagle 迁入库失败");
    }
    fs::create_dir_all(&library).expect("创建 Eagle 迁入库失败");
    let backend = Fullfold::open(&library).expect("打开 Eagle 迁入库失败");
    let cancel = AtomicBool::new(false);

    let started = Instant::now();
    let scan = backend
        .scan_eagle_import(&source, &cancel, &mut |_| {})
        .expect("Eagle 迁入预检失败");
    let scan_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(scan.media_files, count);

    let started = Instant::now();
    let report = backend
        .import_eagle_library(&EagleImportOptions::new(&source), &cancel, &mut |_| {})
        .expect("Eagle 全量迁入失败");
    let import_ms = started.elapsed().as_secs_f64() * 1000.0;
    let peak = peak_rss_bytes();
    assert!(!report.canceled);
    assert_eq!(report.imported, count, "Eagle 全部素材应迁入");
    drop(backend);
    let mb = rss_mb(peak);
    println!(
        "EAGLE_IMPORT items={} fixture_ms={fixture_ms:.1} scan_ms={scan_ms:.1} import_ms={import_ms:.1} per_item_ms={:.2} imported={} folders={} rss_mb={:.1}",
        count,
        import_ms / count.max(1) as f64,
        report.imported,
        report.folders_created,
        mb.unwrap_or(0.0)
    );
    let out = serde_json::json!({
        "items": count,
        "fixture_ms": fixture_ms,
        "scan_ms": scan_ms,
        "import_ms": import_ms,
        "per_item_ms": import_ms / count.max(1) as f64,
        "imported": report.imported,
        "skipped_duplicates": report.skipped_duplicates,
        "skipped_deleted": report.skipped_deleted,
        "failed": report.failed,
        "folders_created": report.folders_created,
        "peak_rss_bytes": peak,
        "peak_rss_mb": mb,
    });
    if let Some(path) = json_path {
        fs::write(path, serde_json::to_string_pretty(&out).unwrap()).expect("写 JSON 失败");
    }
}

#[cfg(not(target_family = "wasm"))]
fn cmd_export(args: &[String]) {
    let library = PathBuf::from(args.get(1).expect("缺少库目录"));
    let dest = arg_value(args, "--dest")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            library
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join("export-bench")
        });
    let json_path = arg_value(args, "--json").map(PathBuf::from);
    let markdown = !args.iter().any(|a| a == "--no-markdown");
    let redact = !args.iter().any(|a| a == "--no-redact");
    let zip = args.iter().any(|a| a == "--zip");
    if dest.exists() {
        fs::remove_dir_all(&dest).ok();
    }
    let backend = Fullfold::open_read_only(&library).expect("只读打开库失败");
    let started = Instant::now();
    let scan = backend
        .scan_library_export(&dest, markdown)
        .expect("整库导出预检失败");
    let scan_ms = started.elapsed().as_secs_f64() * 1000.0;
    let options = LibraryExportOptions {
        markdown,
        redact_local_paths: redact,
        zip,
    };
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let report = backend
        .export_library(&dest, &options, &cancel, &mut |_| {})
        .expect("整库导出失败");
    let export_ms = started.elapsed().as_secs_f64() * 1000.0;
    let peak = peak_rss_bytes();
    assert!(!report.canceled, "导出不应被取消");
    assert_eq!(report.items, scan.items);
    assert!(report.checksums_written);
    let checksums = fs::read_to_string(report.output_dir.join("checksums.sha256"))
        .expect("读取校验清单失败");
    let verified = sync_manifest::verify_checksums(&report.output_dir, &checksums)
        .expect("校验导出包失败");
    assert!(verified.is_ok(), "导出包校验失败：{verified:?}");
    let budget = 300u64 * 1024 * 1024;
    let mb = rss_mb(peak);
    println!(
        "EXPORT items={} files={} bytes={} markdown_files={} scan_ms={scan_ms:.1} export_ms={export_ms:.1} verify={} checked={} peak_rss_mb={:.1} budget_mb=300 within_budget={}",
        report.items,
        report.files,
        report.bytes,
        report.markdown_files,
        verified.is_ok(),
        verified.checked,
        mb.unwrap_or(0.0),
        peak.map(|p| p < budget).unwrap_or(false)
    );
    let out = serde_json::json!({
        "items": report.items,
        "files": report.files,
        "bytes": report.bytes,
        "markdown_files": report.markdown_files,
        "scan_ms": scan_ms,
        "export_ms": export_ms,
        "total_ms": scan_ms + export_ms,
        "checksums_ok": verified.is_ok(),
        "checksums_checked": verified.checked,
        "peak_rss_bytes": peak,
        "peak_rss_mb": mb,
        "budget_bytes": budget,
        "within_budget": peak.map(|p| p < budget).unwrap_or(false),
        "options": {"markdown": markdown, "redact": redact, "zip": zip},
    });
    if let Some(path) = json_path {
        fs::write(path, serde_json::to_string_pretty(&out).unwrap()).expect("写 JSON 失败");
    }
    drop(backend);
}

#[cfg(not(target_family = "wasm"))]
fn cmd_scroll(args: &[String]) {
    let root = PathBuf::from(args.get(1).expect("缺少库目录"));
    let steps = arg_usize(args, "--steps", 200);
    let page = arg_usize(args, "--page", 60).max(1);
    let reps = arg_usize(args, "--reps", 20).max(1);
    let json_path = arg_value(args, "--json").map(PathBuf::from);
    let backend = Fullfold::open(&root).expect("打开库失败");
    let filter = Filter {
        scope: Some(ScopeFilter::Gallery),
        ..Filter::default()
    };
    let total = backend
        .query(&filter, Sort::AddedDesc, 0, 1)
        .expect("统计图库条数失败")
        .total;
    assert!(total > 0, "图库为空，无法测滚动");
    let max_offset = total.saturating_sub(page);
    let mut samples = Vec::with_capacity(steps);
    for step in 0..steps {
        let offset = if max_offset == 0 { 0 } else { (step * page) % (max_offset + 1) };
        let started = Instant::now();
        let result = backend
            .query(&filter, Sort::AddedDesc, offset, page)
            .expect("滚动分页查询失败");
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
        black_box(result);
    }
    let (scroll_p50, scroll_p95, scroll_max, scroll_avg) = stats(&mut samples);

    let mut search_results = Vec::new();
    for (name, filter, text) in [
        (
            "filter_海边日落",
            Filter { text: "海边日落".into(), ..Filter::default() },
            "",
        ),
        ("groups_海边日落", Filter::default(), "海边日落"),
        ("groups_风景", Filter::default(), "风景"),
    ] {
        for _ in 0..2 {
            if text.is_empty() {
                black_box(backend.query(&filter, Sort::AddedDesc, 0, page).expect("搜索预热失败"));
            } else {
                black_box(backend.search_groups(text, None, 24).expect("分组搜索预热失败"));
            }
        }
        let mut samples = Vec::with_capacity(reps);
        for _ in 0..reps {
            let started = Instant::now();
            if text.is_empty() {
                black_box(backend.query(&filter, Sort::AddedDesc, 0, page).expect("搜索失败"));
            } else {
                black_box(backend.search_groups(text, None, 24).expect("分组搜索失败"));
            }
            samples.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        let (p50, p95, max, avg) = stats(&mut samples);
        println!("SCROLL_SEARCH {name} p50={p50:.2}ms p95={p95:.2}ms max={max:.2}ms");
        search_results.push(serde_json::json!({
            "name": name,
            "p50_ms": p50,
            "p95_ms": p95,
            "max_ms": max,
            "avg_ms": avg,
        }));
    }
    let peak = peak_rss_bytes();
    println!(
        "GALLERY_SCROLL items={} steps={} page={} p50={scroll_p50:.2}ms p95={scroll_p95:.2}ms max={scroll_max:.2}ms avg={scroll_avg:.2}ms rss_mb={:.1}",
        total,
        steps,
        page,
        rss_mb(peak).unwrap_or(0.0)
    );
    let out = serde_json::json!({
        "gallery_items": total,
        "steps": steps,
        "page": page,
        "scroll": {
            "p50_ms": scroll_p50,
            "p95_ms": scroll_p95,
            "max_ms": scroll_max,
            "avg_ms": scroll_avg,
        },
        "search": search_results,
        "peak_rss_bytes": peak,
        "peak_rss_mb": rss_mb(peak),
        "note": "核心分页滚动与搜索基线；真实窗口滚轮帧率见 tools/perf/run.py 的 gallery-scroll 场景",
    });
    if let Some(path) = json_path {
        fs::write(path, serde_json::to_string_pretty(&out).unwrap()).expect("写 JSON 失败");
    }
    drop(backend);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("gen") => cmd_gen(&args),
        Some("core") => cmd_core(&args),
        Some("warm-thumbs") => cmd_warm_thumbs(&args),
        Some("body-backfill") => cmd_body_backfill(&args),
        Some("storage") => cmd_storage(&args),
        #[cfg(not(target_family = "wasm"))]
        Some("folder-import") => cmd_folder_import(&args),
        #[cfg(not(target_family = "wasm"))]
        Some("eagle-import") => cmd_eagle_import(&args),
        #[cfg(not(target_family = "wasm"))]
        Some("export") => cmd_export(&args),
        #[cfg(not(target_family = "wasm"))]
        Some("scroll") => cmd_scroll(&args),
        _ => {
            eprintln!(
                "用法：perf_bench <gen|core|warm-thumbs|body-backfill|storage|folder-import|eagle-import|export|scroll> <目录> [--items N] [--images N --articles N --long-articles N --inline-images N --base-images N] [--count N] [--source DIR] [--dest DIR] [--steps N] [--page N] [--reps N] [--ingest-images N] [--quiet-dir DIR] [--quiet-images N] [--trash-dir DIR] [--reset] [--json out.json]"
            );
            std::process::exit(2);
        }
    }
}
