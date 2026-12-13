//! 网页演示内置资料库：8 张真实图片 + 4 篇示范剪藏文章，全部驻留内存，刷新即复位。
//!
//! 资源以 `demo-assets/<相对路径>` 的伪路径标识，`asset_url` 在运行时把它们
//! 映射到静态演示包里的同源 URL（`img()` 在 wasm 下经 [`asset_img`] 走这层映射）。
//! 图库读写、按色筛选、标签/文件夹整理与划词批注全部由本文件的内存实现完成，
//! 界面层调用的是与桌面版完全同一个 `Backend` trait。

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use web_time::{SystemTime, UNIX_EPOCH};

use crate::api::*;

/// 演示素材在静态包里的相对目录前缀。
const PREFIX: &str = "demo-assets/";

// ------------------------------------------------------------------ 网络映射

thread_local! {
    /// 页面所在目录的绝对 URL（以 `/` 结尾），由网页入口在启动时写入。
    static PAGE_BASE: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub(crate) fn set_page_base(base: String) {
    PAGE_BASE.with(|b| *b.borrow_mut() = Some(base));
}

/// 伪路径 → 同源绝对 URL；不是演示素材路径时返回 `None`。
pub(crate) fn asset_url(path: &Path) -> Option<String> {
    let raw = path.to_string_lossy();
    let rel = raw.strip_prefix(PREFIX)?;
    PAGE_BASE.with(|b| {
        let base = b.borrow();
        let base = base.as_deref()?;
        Some(format!("{base}{PREFIX}{rel}"))
    })
}

/// 用 fetch 取一组字节（字体、图片），失败带 URL 上下文。
pub(crate) async fn fetch_bytes(url: &str) -> std::result::Result<Vec<u8>, String> {
    use wasm_bindgen::JsCast as _;
    let window = web_sys::window().ok_or("没有 window")?;
    let value = wasm_bindgen_futures::JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(|e| format!("{url}: {e:?}"))?;
    let response: web_sys::Response = value
        .dyn_into()
        .map_err(|_| format!("{url}: 不是 Response"))?;
    if !response.ok() {
        return Err(format!("{url}: HTTP {}", response.status()));
    }
    let buffer = wasm_bindgen_futures::JsFuture::from(
        response
            .array_buffer()
            .map_err(|e| format!("{url}: {e:?}"))?,
    )
    .await
    .map_err(|e| format!("{url}: {e:?}"))?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

/// 在浏览器新标签页打开链接；被拦截时返回 false。
pub(crate) fn open_url(url: &str) -> bool {
    web_sys::window()
        .and_then(|w| w.open_with_url_and_target(url, "_blank").ok())
        .is_some()
}

// ------------------------------------------------------------------ 数据

struct DemoFolder {
    folder: Folder,
    scope: ScopeFilter,
}

struct DemoData {
    items: Vec<Item>,
    folders: Vec<DemoFolder>,
    /// 文章 Markdown 正文（与 `ArticleDoc.text` 同源）。
    markdown: HashMap<ItemId, String>,
    extra_tags: [Vec<String>; 2],
    next_folder: u64,
}

pub struct DemoBackend {
    info: LibraryInfo,
    data: Mutex<DemoData>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(1_760_000_000_000)
}

fn asset(rel: &str) -> PathBuf {
    PathBuf::from(format!("{PREFIX}{rel}"))
}

fn color_near(a: &str, b: &str) -> bool {
    fn parse(s: &str) -> Option<(i32, i32, i32)> {
        let h = s.trim_start_matches('#');
        if h.len() != 6 {
            return None;
        }
        Some((
            i32::from_str_radix(&h[0..2], 16).ok()?,
            i32::from_str_radix(&h[2..4], 16).ok()?,
            i32::from_str_radix(&h[4..6], 16).ok()?,
        ))
    }
    match (parse(a), parse(b)) {
        (Some(a), Some(b)) => {
            let d2 = (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2) + (a.2 - b.2).pow(2);
            // 与核心库 `COLOR_MATCH_DISTANCE_SQ`（88²）一致。
            d2 <= 88 * 88
        }
        _ => false,
    }
}

/// 从调色板取主色：图库卡片的占位底色也用它。
fn palette(stem: &str) -> Vec<String> {
    let list: &[&str] = match stem {
        "gallery_botanical" => &[
            "#F8F0DD", "#A9A79B", "#6A6D7A", "#C7C5BB", "#F0E4CB", "#929494", "#DBD8CB", "#D7CFB6",
        ],
        "cover_ocean_glass" => &[
            "#ACA89E", "#9D927F", "#C9C9C4", "#7E6E56", "#EAE4DD", "#7CB4CE", "#0B3E8A", "#377BB1",
        ],
        "gallery_vertical_arch" => &[
            "#EDEDEA", "#A1CDEB", "#D0D1D1", "#B0AFAD", "#939595", "#C2E0F3", "#89BDE0", "#655E4C",
        ],
        "gallery_pixel_lighthouse" => &[
            "#0C96E7", "#72CBF0", "#BDE6EE", "#35B6EE", "#374E27", "#898437", "#E6C868", "#749C9D",
        ],
        "cover_typography_grid" => &[
            "#F7F2E6", "#3D5AA7", "#C35C41", "#E8E3DB", "#C6C5D0", "#7C8BB9", "#6F5575", "#C99B96",
        ],
        "cover_architecture" => &[
            "#F0ECE2", "#E3DDD1", "#574E3C", "#CFC3B0", "#8F8777", "#6E6757", "#ABA79B", "#9BCDD9",
        ],
        "gallery_amber_dune" => &[
            "#FBC98F", "#8C482A", "#F9BC7D", "#F8B471", "#B9693A", "#F7AD67", "#F4A761", "#FEECCB",
        ],
        "gallery_neon_grid" => &[
            "#241840", "#0F0F29", "#191336", "#0C0F25", "#141232", "#0B0E23", "#0A0E22", "#302D56",
        ],
        _ => &["#888888"],
    };
    list.iter().map(|c| c.to_string()).collect()
}

struct ImageSeed {
    stem: &'static str,
    file: &'static str,
    ext: &'static str,
    width: u32,
    height: u32,
    bytes: u64,
    title: &'static str,
    note: &'static str,
    folder: &'static str,
    tags: &'static [&'static str],
    favorite: bool,
    source_url: Option<&'static str>,
    age_min: i64,
}

const IMAGES: &[ImageSeed] = &[
    ImageSeed {
        stem: "gallery_botanical",
        file: "gallery_botanical.jpg",
        ext: "jpg",
        width: 896,
        height: 1200,
        bytes: 360_522,
        title: "海螺与海藻 · 博物插画",
        note: "复古铜版画质感，米白纸底上的低饱和蓝绿，适合做书封与品牌插画参考。",
        folder: "fld_web_1",
        tags: &["插画", "植物", "复古"],
        favorite: true,
        source_url: None,
        age_min: 35,
    },
    ImageSeed {
        stem: "cover_ocean_glass",
        file: "cover_ocean_glass.jpg",
        ext: "jpg",
        width: 1200,
        height: 896,
        bytes: 134_036,
        title: "蓝色玻璃 · 光影习作",
        note: "洞石台面上的蓝色玻璃，折射的青色投影很干净，留给产品页做质感参考。",
        folder: "fld_web_3",
        tags: &["摄影", "蓝色", "极简"],
        favorite: false,
        source_url: None,
        age_min: 3 * 60 + 20,
    },
    ImageSeed {
        stem: "gallery_vertical_arch",
        file: "gallery_vertical_arch.jpg",
        ext: "jpg",
        width: 896,
        height: 1200,
        bytes: 104_842,
        title: "白色拱门与海",
        note: "基克拉泽斯式的白墙与拱门，海天一线；配色只有白、灰与海蓝。",
        folder: "fld_web_3",
        tags: &["建筑", "旅行", "极简"],
        favorite: true,
        source_url: None,
        age_min: 9 * 60,
    },
    ImageSeed {
        stem: "gallery_pixel_lighthouse",
        file: "gallery_pixel_lighthouse.jpg",
        ext: "jpg",
        width: 1024,
        height: 1024,
        bytes: 295_097,
        title: "像素灯塔",
        note: "像素画的空气感示范：远山、灯塔与云层的色彩层次。",
        folder: "fld_web_1",
        tags: &["像素", "插画", "蓝色"],
        favorite: false,
        source_url: None,
        age_min: 26 * 60,
    },
    ImageSeed {
        stem: "cover_typography_grid",
        file: "cover_typography_grid.jpg",
        ext: "jpg",
        width: 1280,
        height: 714,
        bytes: 171_560,
        title: "包豪斯圆与网格",
        note: "蓝橙撞色 + 四分之一圆，经典包豪斯构成，适合做海报排版练习。",
        folder: "fld_web_2",
        tags: &["海报", "排版", "包豪斯"],
        favorite: true,
        source_url: None,
        age_min: 2 * 24 * 60,
    },
    ImageSeed {
        stem: "cover_architecture",
        file: "cover_architecture.jpg",
        ext: "jpg",
        width: 1280,
        height: 714,
        bytes: 113_638,
        title: "暖光混凝土",
        note: "午后斜光切过混凝土墙面，暖灰与冷蓝的对比值得记录。",
        folder: "fld_web_3",
        tags: &["建筑", "摄影", "暖色"],
        favorite: false,
        source_url: None,
        age_min: 3 * 24 * 60,
    },
    ImageSeed {
        stem: "gallery_amber_dune",
        file: "gallery_amber_dune.png",
        ext: "png",
        width: 1100,
        height: 1380,
        bytes: 39_382,
        title: "琥珀沙丘 · 渐变海报",
        note: "从奶油到琥珀的垂直渐变，日落与沙丘剪影，做落地页头图很稳。",
        folder: "fld_web_1",
        tags: &["海报", "渐变", "暖色"],
        favorite: false,
        source_url: None,
        age_min: 4 * 24 * 60,
    },
    ImageSeed {
        stem: "gallery_neon_grid",
        file: "gallery_neon_grid.png",
        ext: "png",
        width: 1280,
        height: 800,
        bytes: 12_365,
        title: "霓虹透视网格",
        note: "深底上的青与品红透视网格，赛博氛围的科技向背景。",
        folder: "fld_web_2",
        tags: &["海报", "霓虹", "科技"],
        favorite: false,
        source_url: Some("https://example.com/inspiration/neon-grid"),
        age_min: 5 * 24 * 60,
    },
];

#[derive(Clone, Copy)]
enum ArticleSeed {
    LocalFirst,
    ColorSystem,
    Snapshot,
    PixelAir,
}

impl ArticleSeed {
    fn meta(
        self,
    ) -> (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static [&'static str],
        &'static str,
    ) {
        // (标题, 作者, 来源, 摘要, 标签, 封面图 stem)
        match self {
            ArticleSeed::LocalFirst => (
                "本地优先：把作品留在自己手里",
                "林间信",
                "https://example.com/notes/local-first",
                "云端服务会关闭，订阅会到期；本地优先是一种把数据主权还给使用者的软件设计。",
                &["本地优先", "随笔"],
                "gallery_botanical",
            ),
            ArticleSeed::ColorSystem => (
                "色彩系统：从主色提取到语义色",
                "陈默",
                "https://example.com/design/color-system",
                "从一张图里提取主色只是起点，真正让界面稳定的是把颜色组织成有层级的语义色。",
                &["设计系统", "色彩"],
                "cover_typography_grid",
            ),
            ArticleSeed::Snapshot => (
                "高保真剪藏与轻量阅读的平衡",
                "林间信",
                "https://example.com/notes/fidelity",
                "剪藏的难点不是把网页存下来，而是让三个月后的你还能顺畅地读完它。",
                &["剪藏", "浏览器"],
                "cover_ocean_glass",
            ),
            ArticleSeed::PixelAir => (
                "像素画里的空气感",
                "九号",
                "https://example.com/art/pixel-air",
                "像素画并不等于粗糙。控制色数、留出空气，是让画面透气最关键的两件事。",
                &["像素", "插画"],
                "gallery_pixel_lighthouse",
            ),
        }
    }

    fn body(self, base: &str) -> String {
        match self {
            ArticleSeed::LocalFirst => format!(
                r#"## 数据在谁手里

我们习惯把作品放进云盘：上传、同步、分享。可云端服务会关闭，订阅会到期，账户会被冻结。当这一切发生时，留在硬盘上的那份原件，才是真正的底稿。

> 本地优先不是拒绝云，而是让本地副本成为事实的来源。

## 三个朴素的约定

- 数据永远以可读的文件形式存放在你自己的目录里；
- 索引、缩略图都是缓存，删掉可以重建；
- 迁移不依赖任何一家公司，换一台电脑就是复制一个文件夹。

![博物插画风格的剪贴簿]({base}demo-assets/showcase/gallery_botanical.jpg)

## 剪藏也是这样

一份剪藏应该像一张标本纸：原图、正文、来源链接都在条目目录里，看得见、摸得着。浏览器扩展只是入口，桌面端才是归宿。

> 让文件自己说话，软件负责把它们读得更好看。

这就是 Fullfold 的起点。"#
            ),
            ArticleSeed::ColorSystem => format!(
                r#"## 从一张图里取色

设计师常做的事情是：看到一张好图，把它拖进取色器，拿一组主色去铺界面。这一步很快，但离一套可维护的色彩系统还很远。

![包豪斯构成练习]({base}demo-assets/showcase/cover_typography_grid.jpg)

## 语义色：颜色的岗位

主色只是素材。真正的界面颜色应该按岗位命名：

- **surface**：大面积底色，决定空间感；
- **text / text-secondary**：正文与辅助信息；
- **border**：分隔与容器边界；
- **accent**：操作与强调，全界面只留一个。

> 主色回答「这个品牌像什么」，语义色回答「这块区域该做什么」。

## 一个实用的检查

把界面截图转成灰度，如果层级仍然清楚，说明你的色彩系统在语义上是成立的，而不是靠颜色硬撑。

从图片提取的调色板适合做灵感板，但落地成 token 时，一定要重命名为语义角色，并写进设计文档。"#
            ),
            ArticleSeed::Snapshot => format!(
                r#"## 存下来，不等于读得完

很多剪藏工具的默认动作是「保存整个网页」：脚本、广告、弹窗、跟踪像素，一并落盘。三个月后打开，字体丢了、图片裂了，阅读体验比原始网页更糟。

## 两条路

一条是高保真快照：完整保存 DOM 与样式表，提供接近原网页的浏览体验，适合排版复杂的文章。另一条是正文提取：只要文字与关键图片，生成干净的 Markdown，适合长期阅读与二次整理。

> 理想的产品应该两条路都留：快照负责「原样」，正文负责「好读」。

![蓝色玻璃与光影]({base}demo-assets/showcase/cover_ocean_glass.jpg)

## 离线是底线

断网的高铁、没有信号的咖啡馆，都是阅读发生的真实场景。把正文与图片本地化，比任何花哨的在线功能都更值得优先实现。"#
            ),
            ArticleSeed::PixelAir => format!(
                r#"## 色数越少，越要克制

像素画的第一课是限制：有限的调色板迫使你思考每一块颜色的职责。天空未必需要十种蓝，三层渐变加一条高光，反而更通透。

![像素灯塔]({base}demo-assets/showcase/gallery_pixel_lighthouse.jpg)

## 留白就是空气

云的轮廓不要画满，让二值抖动去表现边缘；海面只画主光带，其余交给观者的眼睛补全。

> 像素画的「空气感」，来自敢于不画的部分。

## 构图的小技巧

把视觉重心放在三分线附近，比如这座灯塔。前景的悬崖用暖黄，远景的海用冷蓝，冷暖一拉开，空间就立住了。

![白色拱门与海]({base}demo-assets/showcase/gallery_vertical_arch.jpg)

用同样的思路看摄影，你会发现这条规律在真实世界里同样成立：白色的墙、蓝色的海，中间是光。"#
            ),
        }
    }

    fn inline_images(self) -> &'static [(&'static str, u32, u32)] {
        match self {
            ArticleSeed::LocalFirst => &[("gallery_botanical", 896, 1200)],
            ArticleSeed::ColorSystem => &[("cover_typography_grid", 1280, 714)],
            ArticleSeed::Snapshot => &[("cover_ocean_glass", 1200, 896)],
            ArticleSeed::PixelAir => &[
                ("gallery_pixel_lighthouse", 1024, 1024),
                ("gallery_vertical_arch", 896, 1200),
            ],
        }
    }

    fn file_stem(self) -> &'static str {
        match self {
            ArticleSeed::LocalFirst => "local-first",
            ArticleSeed::ColorSystem => "color-system",
            ArticleSeed::Snapshot => "snapshot-fidelity",
            ArticleSeed::PixelAir => "pixel-air",
        }
    }

    fn folder(self) -> &'static str {
        match self {
            ArticleSeed::LocalFirst | ArticleSeed::PixelAir | ArticleSeed::Snapshot => "fld_web_4",
            ArticleSeed::ColorSystem => "fld_web_5",
        }
    }

    /// 划词批注：(引文, 颜色, 批注文字)。
    fn annotations(self) -> &'static [(&'static str, &'static str, &'static str)] {
        match self {
            ArticleSeed::LocalFirst => &[
                (
                    "本地优先不是拒绝云，而是让本地副本成为事实的来源。",
                    "yellow",
                    "这就是本地优先最准确的定义。",
                ),
                (
                    "让文件自己说话，软件负责把它们读得更好看。",
                    "blue",
                    "一句可以印在官网首页的话。",
                ),
            ],
            ArticleSeed::ColorSystem => &[
                (
                    "主色回答「这个品牌像什么」，语义色回答「这块区域该做什么」。",
                    "yellow",
                    "团队评审时可以直接引用这条。",
                ),
                (
                    "把界面截图转成灰度，如果层级仍然清楚，说明你的色彩系统在语义上是成立的",
                    "green",
                    "立刻可执行的检查方法。",
                ),
            ],
            ArticleSeed::Snapshot => &[(
                "理想的产品应该两条路都留：快照负责「原样」，正文负责「好读」。",
                "pink",
                "Fullfold 的两个阅读模式正好对上了。",
            )],
            ArticleSeed::PixelAir => &[(
                "像素画的「空气感」，来自敢于不画的部分。",
                "yellow",
                "留白思维，放在排版上也成立。",
            )],
        }
    }
}

const ARTICLES: &[ArticleSeed] = &[
    ArticleSeed::LocalFirst,
    ArticleSeed::ColorSystem,
    ArticleSeed::Snapshot,
    ArticleSeed::PixelAir,
];

fn find_highlight(md: &str, quote: &str) -> Option<(usize, usize)> {
    let start = md.find(quote)?;
    Some((start, start + quote.len()))
}

fn build_image_items(now: i64) -> Vec<Item> {
    IMAGES
        .iter()
        .enumerate()
        .map(|(i, seed)| Item {
            id: format!("cap_web_img_{:02}", i + 1),
            title: seed.title.to_string(),
            note: seed.note.to_string(),
            tags: seed.tags.iter().map(|t| t.to_lowercase()).collect(),
            folders: vec![seed.folder.to_string()],
            favorite: seed.favorite,
            kind: ItemKind::Image,
            status: ItemStatus::Filed,
            added_at: now - seed.age_min * 60_000,
            original_filename: seed.file.to_string(),
            ext: seed.ext.to_string(),
            bytes: seed.bytes,
            width: seed.width,
            height: seed.height,
            sha256: format!("{:064x}", 0x5EED_0000u64 + i as u64),
            palette: palette(seed.stem),
            source_path: Some(format!("演示包内置素材 · {}", seed.file)),
            source_url: seed.source_url.map(str::to_string),
            author: None,
            published_at: None,
            excerpt: None,
            reading_min: 0,
            duration_ms: 0,
            cover: None,
            inline_images: Vec::new(),
            site_icon: None,
            render: None,
            read: true,
            read_progress: 0.0,
            highlights: Vec::new(),
            failed_images: Vec::new(),
            failed_images_dismissed: false,
            deleted_at: None,
        })
        .collect()
}

fn build_article_items(now: i64, base: &str, markdown: &mut HashMap<ItemId, String>) -> Vec<Item> {
    ARTICLES
        .iter()
        .enumerate()
        .map(|(i, seed)| {
            let (title, author, source_url, excerpt, tags, cover) = seed.meta();
            let body = seed.body(base);
            let id = format!("cap_web_art_{:02}", i + 1);
            let highlights = seed
                .annotations()
                .iter()
                .enumerate()
                .filter_map(|(k, (quote, color, note))| {
                    let (start, end) = find_highlight(&body, quote)?;
                    Some(Highlight {
                        id: format!("hl_web_{}_{}", i + 1, k + 1),
                        start,
                        end,
                        quote: quote.to_string(),
                        color: color.to_string(),
                        note: note.to_string(),
                        created_at: now - (i as i64 + 1) * 3_600_000,
                    })
                })
                .collect::<Vec<_>>();
            let inline_images = seed
                .inline_images()
                .iter()
                .map(|(stem, w, h)| {
                    let file = IMAGES
                        .iter()
                        .find(|s| s.stem == *stem)
                        .map(|s| s.file)
                        .unwrap_or("gallery_botanical.jpg");
                    InlineImage {
                        path: format!("{base}demo-assets/showcase/{file}"),
                        width: *w,
                        height: *h,
                    }
                })
                .collect();
            let cover_file = IMAGES
                .iter()
                .find(|s| s.stem == cover)
                .map(|s| s.file)
                .unwrap_or("gallery_botanical.jpg");
            let body_bytes = body.len() as u64;
            markdown.insert(id.clone(), body);
            Item {
                id,
                title: title.to_string(),
                note: String::new(),
                tags: tags.iter().map(|t| t.to_lowercase()).collect(),
                folders: vec![seed.folder().to_string()],
                favorite: i == 1,
                kind: ItemKind::Article,
                status: ItemStatus::Filed,
                added_at: now - (i as i64 * 7 + 2) * 60 * 60_000,
                original_filename: format!("{}.md", seed.file_stem()),
                ext: "md".to_string(),
                bytes: body_bytes,
                width: 0,
                height: 0,
                sha256: format!("{:064x}", 0xA27_0000u64 + i as u64),
                palette: palette(cover),
                source_path: Some(format!("演示文章 · {}.md", seed.file_stem())),
                source_url: Some(source_url.to_string()),
                author: Some(author.to_string()),
                published_at: Some("2026年11月".to_string()),
                excerpt: Some(excerpt.to_string()),
                reading_min: 4 + i as u32,
                duration_ms: 0,
                cover: Some(format!("{PREFIX}showcase/{cover_file}")),
                // 外链图片未本地化的提示对演示没有意义，直接标记为已关闭。
                inline_images,
                site_icon: None,
                render: None,
                read: i != 0,
                read_progress: if i == 0 { 0.0 } else { 0.35 },
                highlights,
                failed_images: Vec::new(),
                failed_images_dismissed: true,
                deleted_at: None,
            }
        })
        .collect()
}

fn build_folders() -> Vec<DemoFolder> {
    let raw = [
        ("fld_web_1", "灵感", None, ScopeFilter::Gallery),
        ("fld_web_2", "设计参考", None, ScopeFilter::Gallery),
        ("fld_web_3", "摄影", None, ScopeFilter::Gallery),
        ("fld_web_4", "深度阅读", None, ScopeFilter::Clips),
        ("fld_web_5", "设计系统", None, ScopeFilter::Clips),
    ];
    raw.iter()
        .map(|(id, name, parent, scope)| DemoFolder {
            folder: Folder {
                id: id.to_string(),
                name: name.to_string(),
                parent: parent.map(str::to_string),
                color: None,
                item_count: 0,
            },
            scope: *scope,
        })
        .collect()
}

impl DemoBackend {
    pub fn new() -> Self {
        let base = PAGE_BASE
            .with(|b| b.borrow().clone())
            .unwrap_or_else(|| "/".to_string());
        let now = now_ms();
        let mut markdown = HashMap::new();
        let mut items = build_image_items(now);
        items.extend(build_article_items(now, &base, &mut markdown));
        let extra_tags: [Vec<String>; 2] = [Vec::new(), Vec::new()];
        Self {
            info: LibraryInfo {
                root: PathBuf::from("demo://fullfold-example-library"),
                id: "lib_web_demo".to_string(),
                name: "Fullfold 演示图库".to_string(),
            },
            data: Mutex::new(DemoData {
                items,
                folders: build_folders(),
                markdown,
                extra_tags,
                next_folder: 6,
            }),
        }
    }
}

mod backend;
