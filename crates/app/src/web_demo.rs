//! 网页演示内置资料库：24 张 Unsplash 精选摄影 + 4 篇示范剪藏文章，全部驻留内存，刷新即复位。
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
    /// 外置精选素材库的图片伪路径（`demo-assets/…`）；内置样本走 `IMAGES`。
    asset_files: HashMap<ItemId, PathBuf>,
    /// 外置素材库的 360px 列表缩略图伪路径；列表只解码小图，原图留给快看/详情。
    thumb_files: HashMap<ItemId, PathBuf>,
    /// 已本地化的离线快照伪路径；网页端没有内嵌 WebView 时退回浏览器新标签页。
    snapshots: HashMap<ItemId, PathBuf>,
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

/// 文章封面与插图仍引用官网原有的示范素材：文件继续随演示包分发，
/// 只是不再作为图库条目展示。
fn cover_file(stem: &str) -> &'static str {
    match stem {
        "cover_ocean_glass" => "cover_ocean_glass.jpg",
        "gallery_vertical_arch" => "gallery_vertical_arch.jpg",
        "gallery_pixel_lighthouse" => "gallery_pixel_lighthouse.jpg",
        "cover_typography_grid" => "cover_typography_grid.jpg",
        "cover_architecture" => "cover_architecture.jpg",
        _ => "gallery_botanical.jpg",
    }
}

/// 从调色板取主色：文章封面的占位底色也用它。
fn cover_palette(stem: &str) -> Vec<String> {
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
        _ => &["#888888"],
    };
    list.iter().map(|c| c.to_string()).collect()
}

struct ImageSeed {
    file: &'static str,
    ext: &'static str,
    width: u32,
    height: u32,
    bytes: u64,
    title: &'static str,
    note: &'static str,
    folder: &'static str,
    tags: &'static [&'static str],
    palette: &'static [&'static str],
    author: &'static str,
    favorite: bool,
    source_url: Option<&'static str>,
    age_min: i64,
}

/// 24 张 Unsplash 精选摄影：构图干净、横竖错落，覆盖 12 色筛选的每个色系。
const IMAGES: &[ImageSeed] = &[
    ImageSeed {
        file: "web_01_cobalt_fold.webp", ext: "webp", width: 1150, height: 862, bytes: 58370,
        title: "钴蓝天空下的混凝土折面", note: "仰拍的混凝土折面把天空切成锐利三角，钴蓝与暖灰的撞色干净得像色卡。",
        folder: "fld_web_1", tags: &["建筑", "极简", "蓝调", "光影"],
        palette: &["#131B21", "#4B88CC", "#629CDF", "#3575B9", "#A89C87", "#B9AD98", "#41484E", "#83837E"],
        author: "Serhii Tyaglovsky", source_url: Some("https://unsplash.com/photos/low-angle-photography-of-gray-concrete-building-under-calm-blue-sky-2IDFHqBvUm4"),
        favorite: true, age_min: 12,
    },
    ImageSeed {
        file: "web_02_clay_sunlight.webp", ext: "webp", width: 746, height: 1150, bytes: 223684,
        title: "米棕墙面上的斜阳切片", note: "米棕墙面上的一斜暖阳，材质颗粒被光磨得很软，适合做空间底色参考。",
        folder: "fld_web_1", tags: &["建筑", "光影", "极简", "陶土"],
        palette: &["#DAC9B3", "#6F5F49", "#E2D3C1", "#5A4A38", "#CEBAA1", "#8A7960", "#43372A", "#AD9B81"],
        author: "Vino Li", source_url: Some("https://unsplash.com/photos/brown-concrete-wall-55nuS2rUYmQ"),
        favorite: false, age_min: 38,
    },
    ImageSeed {
        file: "web_03_three_windows.webp", ext: "webp", width: 1150, height: 767, bytes: 40888,
        title: "白墙与三扇窗的光影默片", note: "白墙与三扇窗，光影像默片一样安静；留白比例几乎可以直接照搬到版式里。",
        folder: "fld_web_1", tags: &["建筑", "黑白", "极简", "光影"],
        palette: &["#9C999B", "#908B8D", "#E4E8EA", "#A5A4A6", "#D2D6D9", "#B3B4B7", "#C1C4C7"],
        author: "Bernard Hermant", source_url: Some("https://unsplash.com/photos/white-painted-wall-PrZw3_3xUxI"),
        favorite: true, age_min: 64,
    },
    ImageSeed {
        file: "web_04_aegean_arches.webp", ext: "webp", width: 1150, height: 767, bytes: 41452,
        title: "爱琴海白拱门与湛蓝海平线", note: "爱琴海的白拱门框住一线湛蓝，白与蓝的纯度都极高，度假感扑面而来。",
        folder: "fld_web_1", tags: &["建筑", "蓝调", "极简", "海岸"],
        palette: &["#E3E1E7", "#BFC7DC", "#BEADA6", "#8F8278", "#5B8BAF", "#6F6053", "#7EA6C7", "#4E3A24"],
        author: "Sebastian Frederik Jacobsen", source_url: Some("https://unsplash.com/photos/minimalist-white-building-with-arched-entry-and-ocean-view-1njwyeX3epc"),
        favorite: false, age_min: 95,
    },
    ImageSeed {
        file: "web_07_tatami_morning.webp", ext: "webp", width: 1150, height: 767, bytes: 76530,
        title: "日式明室：榻榻米上的晨光", note: "榻榻米上的晨光把木格影子拉长，暖米色里的秩序感特别适合日式空间提案。",
        folder: "fld_web_1", tags: &["建筑", "日式", "光影", "暖米"],
        palette: &["#11191A", "#2D3123", "#464F33", "#6E6B41", "#52744B", "#939057", "#6F9361", "#A0B377"],
        author: "ayumi kubo", source_url: Some("https://unsplash.com/photos/an-empty-room-with-a-sliding-glass-door-IAgczbi1B-M"),
        favorite: false, age_min: 200,
    },
    ImageSeed {
        file: "web_10_museum_grid.webp", ext: "webp", width: 1150, height: 767, bytes: 205044,
        title: "美术馆天窗的格栅韵律", note: "美术馆天窗的格栅把光切成均匀的条带，黑白灰的节奏克制又高级。",
        folder: "fld_web_1", tags: &["建筑", "几何", "黑白", "极简"],
        palette: &["#708082", "#819091", "#94A2A2", "#5E6D71", "#4D5B60", "#3D494F", "#DFE7E2", "#AEBBB9"],
        author: "Claudio Mezzasalma", source_url: Some("https://unsplash.com/photos/gray-ceiling-1qZ94JesPi4"),
        favorite: true, age_min: 310,
    },
    ImageSeed {
        file: "web_11_white_gallery.webp", ext: "webp", width: 1150, height: 767, bytes: 21636,
        title: "白色天光画廊的呼吸感", note: "白色天光画廊的呼吸感：没有一件多余的东西，光本身成了展品。",
        folder: "fld_web_1", tags: &["建筑", "极简", "光影", "暖米"],
        palette: &["#AFB1B0", "#BDBFBF", "#CED0D1", "#A0A2A0", "#F2F3F4", "#DDDEE0", "#868784", "#5F6062"],
        author: "Felipe Barradas", source_url: Some("https://unsplash.com/photos/a-group-of-people-standing-inside-of-a-white-building-yWeFhJVcJtA"),
        favorite: false, age_min: 520,
    },
    ImageSeed {
        file: "web_14_golden_arcade.webp", ext: "webp", width: 733, height: 1150, bytes: 27908,
        title: "金色拱廊的幽深回声", note: "金色拱廊层层退进，暖光在拱券之间回响，纵向构图特别有电影场景感。",
        folder: "fld_web_1", tags: &["建筑", "陶土", "光影", "电影感"],
        palette: &["#C45F01", "#AA5101", "#141703", "#F99802", "#FEC904", "#433F06", "#FAF05F", "#FBFAD1"],
        author: "Ilker Ozmen", source_url: Some("https://unsplash.com/photos/golden-arches-illuminate-a-dark-green-patterned-hallway-fYMfECgxOkg"),
        favorite: true, age_min: 660,
    },
    ImageSeed {
        file: "web_12_wood_spiral.webp", ext: "webp", width: 1150, height: 767, bytes: 53134,
        title: "木质螺旋梯的温柔曲线", note: "木质螺旋梯的曲线温柔地收进画面中心，暖橙木色配冷灰墙，安静又有力量。",
        folder: "fld_web_3", tags: &["建筑", "曲线", "暖光", "电影感"],
        palette: &["#716864", "#532711", "#93837A", "#AF643A", "#924010", "#C78A65", "#514744", "#E5AA7E"],
        author: "Declan Sun", source_url: Some("https://unsplash.com/photos/modern-spiral-staircase-with-wooden-accents-and-lighting-CHzZ86gcaSc"),
        favorite: false, age_min: 1560,
    },
    ImageSeed {
        file: "web_17_green_glass.webp", ext: "webp", width: 1150, height: 767, bytes: 71832,
        title: "青绿玻璃的漩涡切片", note: "青绿玻璃的漩涡切片像一块凝固的海水，通透的绿在暗底上格外清凉。",
        folder: "fld_web_3", tags: &["静物", "玻璃", "绿调", "抽象"],
        palette: &["#314C55", "#45676A", "#618282", "#1B2A3C", "#849E9D", "#A7BBB9", "#C7DCD9", "#309185"],
        author: "Rick Rothenberg", source_url: Some("https://unsplash.com/photos/a-computer-generated-image-of-an-abstract-design-QpPdRQEe8VI"),
        favorite: false, age_min: 1815,
    },
    ImageSeed {
        file: "web_20_glazed_pots.webp", ext: "webp", width: 1150, height: 1150, bytes: 43224,
        title: "彩釉陶罐的色彩三重奏", note: "彩釉陶罐的色彩三重奏：赭红、芥黄与陶白排成一列，静物摆拍的范本。",
        folder: "fld_web_3", tags: &["静物", "陶瓷", "色彩", "陶土"],
        palette: &["#BBA78D", "#3E2616", "#61452E", "#0C0F10", "#8A7258", "#D8CCB9", "#456E88", "#C2582F"],
        author: "OMK", source_url: Some("https://unsplash.com/photos/a-stack-of-bowls-and-a-vase-Uo2W75MB8uU"),
        favorite: true, age_min: 2880,
    },
    ImageSeed {
        file: "web_25_brick_seam.webp", ext: "webp", width: 862, height: 1150, bytes: 162882,
        title: "橙砖与蓝缝的工业切片", note: "橙砖与蓝缝的工业切片，两个互补色被砌进同一面墙，粗粝里透着精确。",
        folder: "fld_web_3", tags: &["材质", "工业", "陶土", "肌理"],
        palette: &["#C67B26", "#9F622D", "#0E0C0C", "#233A48", "#744E2A", "#336381", "#A87B4F", "#402914"],
        author: "Irfan Erika", source_url: Some("https://unsplash.com/photos/rough-orange-brick-with-blue-mortar-ufTZBg6-PJg"),
        favorite: false, age_min: 2930,
    },
    ImageSeed {
        file: "web_53_balcony_rhythm.webp", ext: "webp", width: 920, height: 1150, bytes: 54292,
        title: "黑白阳台的重复韵律", note: "黑白阳台的重复韵律，一层层叠上去的几何秩序，极简建筑摄影的教科书。",
        folder: "fld_web_3", tags: &["城市", "建筑", "黑白", "几何"],
        palette: &["#5F5F5F", "#F9F9F9", "#898989", "#3C3C3C", "#191919", "#E6E6E6", "#9F9F9F", "#C9C9C9"],
        author: "Jimmy Jin", source_url: Some("https://unsplash.com/photos/a-black-and-white-photo-of-a-building-with-balconies-E2xCn_24c4w"),
        favorite: false, age_min: 4325,
    },
    ImageSeed {
        file: "web_38_green_surge.webp", ext: "webp", width: 647, height: 1150, bytes: 152382,
        title: "青绿涌浪的呼吸", note: "青绿涌浪的呼吸：浪脊被光勾亮，整片海像一块正在翻面的丝绸。",
        folder: "fld_web_2", tags: &["自然", "海洋", "绿调", "电影感"],
        palette: &["#182225", "#15343C", "#376C7B", "#538596", "#779EAD", "#274A56", "#9DB4C0", "#135764"],
        author: "Ivan Bandura", source_url: Some("https://unsplash.com/photos/blue-sea-water-2FEE6BR343k"),
        favorite: true, age_min: 4355,
    },
    ImageSeed {
        file: "web_41_fog_firs.webp", ext: "webp", width: 767, height: 1150, bytes: 31870,
        title: "雾中冷杉的层次", note: "雾中冷杉的层次一层淡过一层，绿色被雾洗成灰调，安静得能听见空气。",
        folder: "fld_web_2", tags: &["自然", "森林", "雾", "电影感"],
        palette: &["#2F3832", "#222A26", "#A9B2B5", "#98A1A4", "#474F4D", "#889194", "#778082", "#636B6B"],
        author: "Žan Janžekovič", source_url: Some("https://unsplash.com/photos/green-trees-covered-by-fog-fttE1wlvPZ4"),
        favorite: false, age_min: 5760,
    },
    ImageSeed {
        file: "web_45_dune_wanderer.webp", ext: "webp", width: 1150, height: 821, bytes: 32528,
        title: "暮色沙丘上的孤影", note: "暮色沙丘上的孤影：橙红沙脊与深色人影的比例刚好，孤独感拉满。",
        folder: "fld_web_2", tags: &["自然", "沙漠", "电影感", "陶土"],
        palette: &["#824639", "#FC8D67", "#FFA369", "#EE7B62", "#FEB86B", "#6A3B33", "#D7995F", "#AF7650"],
        author: "Alexander Psiuk", source_url: Some("https://unsplash.com/photos/a-lone-person-standing-in-the-middle-of-a-desert-iyyFvbwmDPk"),
        favorite: false, age_min: 5805,
    },
    ImageSeed {
        file: "web_47_indigo_sea.webp", ext: "webp", width: 862, height: 1150, bytes: 37918,
        title: "靛蓝暮色下的静海", note: "靛蓝暮色下的静海，海平线几乎消失，只剩一整块深蓝在呼吸。",
        folder: "fld_web_2", tags: &["自然", "海岸", "暮紫", "极简"],
        palette: &["#323DB1", "#4D55C7", "#7272D4", "#9E8BD0", "#654B8F", "#C6A2CE", "#1B1A4A", "#3D3476"],
        author: "Sude Soyluturk", source_url: Some("https://unsplash.com/photos/body-of-water-during-sunset-01-B0-u5oj4"),
        favorite: true, age_min: 7200,
    },
    ImageSeed {
        file: "web_48_violet_dusk.webp", ext: "webp", width: 1150, height: 767, bytes: 31238,
        title: "暮紫海面的余晖", note: "暮紫海面的余晖，粉紫渐变从海面一直烧到天边，适合做黄昏色调参考。",
        folder: "fld_web_2", tags: &["自然", "海岸", "暮紫", "电影感"],
        palette: &["#CBA8C9", "#E4BED1", "#A88EB9", "#79709D", "#4B5578", "#25384D", "#F3B5AD", "#BA8094"],
        author: "Guilherme Bustamante", source_url: Some("https://unsplash.com/photos/ocean-under-cloudy-sky-during-daytime-8Q05io-222M"),
        favorite: false, age_min: 7240,
    },
    ImageSeed {
        file: "web_27_green_orange_wall.webp", ext: "webp", width: 767, height: 1150, bytes: 33154,
        title: "绿墙橙窗的色彩对位", note: "绿墙橙窗的色彩对位，大面积饱和色被窗框切成规整色块，撞得漂亮又不吵。",
        folder: "fld_web_4", tags: &["几何", "色彩", "绿调", "建筑"],
        palette: &["#1E221C", "#373825", "#5982B4", "#575F54", "#B22909", "#8F8F7F", "#E37410", "#F2A63F"],
        author: "Darya Jum", source_url: Some("https://unsplash.com/photos/a-tall-building-with-a-red-light-on-its-windows-hmh-8IG1yNQ"),
        favorite: false, age_min: 8640,
    },
    ImageSeed {
        file: "web_28_stripe_facade.webp", ext: "webp", width: 1150, height: 862, bytes: 47440,
        title: "彩条立面的节奏练习", note: "彩条立面的节奏练习，蓝绿青紫被压成等宽条纹，像一张可以听的谱子。",
        folder: "fld_web_4", tags: &["几何", "色彩", "竖线", "建筑"],
        palette: &["#B4C8CC", "#980C5F", "#749AE1", "#082E85", "#281654", "#905E8D", "#076AA2", "#276CD4"],
        author: "Mateusz Derks", source_url: Some("https://unsplash.com/photos/multicolored-abstract-art-AREtip90zGM"),
        favorite: true, age_min: 8670,
    },
    ImageSeed {
        file: "web_31_mono_blocks.webp", ext: "webp", width: 1150, height: 767, bytes: 4878,
        title: "黑白块影的极简构成", note: "黑白块影的极简构成，明暗被切成几块纯色，构图干净到只剩几何。",
        folder: "fld_web_4", tags: &["几何", "光影", "黑白", "极简"],
        palette: &["#12161C", "#DDD4CC", "#C6C1BC", "#2C3135", "#454A4E", "#676B6D", "#AAA8A7", "#8A8A8A"],
        author: "Jr Korpa", source_url: Some("https://unsplash.com/photos/a-black-and-white-photo-of-a-light-coming-through-a-window-XeeT24EWsZk"),
        favorite: false, age_min: 10080,
    },
    ImageSeed {
        file: "web_33_pink_cyan_split.webp", ext: "webp", width: 1150, height: 647, bytes: 50990,
        title: "粉青墙面的清晨分割", note: "粉青墙面的清晨分割，两种低饱和色在墙角相遇，温柔得像一层薄雾。",
        folder: "fld_web_4", tags: &["几何", "色彩", "粉调", "极简"],
        palette: &["#DEAEC6", "#7FCFC8", "#CF99B4", "#67C3BA", "#50AEA4", "#D0CCC8", "#E8DEDB", "#B7829F"],
        author: "Nayeli Leal", source_url: Some("https://unsplash.com/photos/white-leather-strap-on-green-wall-RyJJV0fN_KA"),
        favorite: false, age_min: 10105,
    },
    ImageSeed {
        file: "web_37_cobalt_window.webp", ext: "webp", width: 862, height: 1150, bytes: 19464,
        title: "钴蓝木墙上的白窗", note: "钴蓝木墙上的白窗，深蓝被阳光晒出木纹，白窗像一枚干净的取景框。",
        folder: "fld_web_4", tags: &["几何", "色彩", "钴蓝", "极简"],
        palette: &["#0236D5", "#D4DAE6", "#0C85F5", "#546FD5", "#ADAEB8", "#0E1117", "#68696E", "#2D48AF"],
        author: "Khashayar Kouchpeydeh", source_url: Some("https://unsplash.com/photos/white-and-blue-wooden-wall-9-KMlivWeSA"),
        favorite: true, age_min: 11520,
    },
    ImageSeed {
        file: "web_61_blue_night_road.webp", ext: "webp", width: 767, height: 1150, bytes: 64852,
        title: "蓝调夜路的反光", note: "蓝调夜路的反光把街灯拉成长线，冷蓝夜里的一点暖光，赛博又克制。",
        folder: "fld_web_4", tags: &["城市", "夜", "雨", "蓝调"],
        palette: &["#101214", "#051E27", "#053141", "#055169", "#410B15", "#067592", "#16A3C1", "#890D1B"],
        author: "Platon Matakaev", source_url: Some("https://unsplash.com/photos/a-city-street-at-night-with-cars-parked-on-the-side-of-the-road-oRJsHUlm63I"),
        favorite: false, age_min: 11560,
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
            ArticleSeed::LocalFirst | ArticleSeed::PixelAir | ArticleSeed::Snapshot => "fld_web_5",
            ArticleSeed::ColorSystem => "fld_web_6",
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
            palette: seed.palette.iter().map(|c| c.to_string()).collect(),
            source_path: Some(crate::i18n::tf("演示包内置素材 · {0}", &[("0", seed.file.to_string())])),
            source_url: seed.source_url.map(str::to_string),
            author: Some(seed.author.to_string()),
            published_at: None,
            excerpt: None,
            reading_min: 0,
            duration_ms: 0,
            expected_bytes: None,
            platform: None,
            video_file: None,
            videos: Vec::new(),
            cover: None,
            image_widths: Default::default(), inline_images: Vec::new(),
            site_icon: None,
            render: None,
            read: true,
            read_progress: 0.0,
            highlights: Vec::new(),
            failed_images: Vec::new(),
            failed_images_dismissed: false,
            deleted_at: None,
            quiet_doc: None,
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
                    Some(Highlight { prefix: String::new(), style: Default::default(), suffix: String::new(), 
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
                    let file = cover_file(stem);
                    InlineImage {
                        path: format!("{base}demo-assets/showcase/{file}"),
                        width: *w,
                        height: *h,
                    }
                })
                .collect();
            let cover_name = cover_file(cover);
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
                palette: cover_palette(cover),
                source_path: Some(crate::i18n::tf("演示文章 · {0}.md", &[("0", seed.file_stem().to_string())])),
                source_url: Some(source_url.to_string()),
                author: Some(author.to_string()),
                published_at: Some(crate::i18n::t("2026年11月").to_string()),
                excerpt: Some(excerpt.to_string()),
                reading_min: 4 + i as u32,
                duration_ms: 0,
                expected_bytes: None,
                platform: None,
                video_file: None,
                videos: Vec::new(),
                cover: Some(format!("{PREFIX}showcase/{cover_name}")),
                // 外链图片未本地化的提示对演示没有意义，直接标记为已关闭。
                image_widths: Default::default(), inline_images,
                site_icon: None,
                render: None,
                read: i != 0,
                read_progress: if i == 0 { 0.0 } else { 0.35 },
                highlights,
                failed_images: Vec::new(),
                failed_images_dismissed: true,
                deleted_at: None,
                quiet_doc: None,
            }
        })
        .collect()
}

fn build_folders() -> Vec<DemoFolder> {
    let raw = [
        ("fld_web_1", "建筑与光影", None, ScopeFilter::Gallery),
        ("fld_web_2", "自然与海岸", None, ScopeFilter::Gallery),
        ("fld_web_3", "空间与质感", None, ScopeFilter::Gallery),
        ("fld_web_4", "色彩灵感", None, ScopeFilter::Gallery),
        ("fld_web_5", "深度阅读", None, ScopeFilter::Clips),
        ("fld_web_6", "设计系统", None, ScopeFilter::Clips),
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
        // 外置精选素材库优先：构建脚本把 63 图与精选剪藏转成静态资源与清单，
        // wasm 只在运行时按需加载；没有清单或清单标记为内置样本时回退内置样本。
        if let Some(manifest) = showcase::take() {
            return showcase::backend(&manifest, &base, now);
        }
        let mut markdown = HashMap::new();
        let mut items = build_image_items(now);
        items.extend(build_article_items(now, &base, &mut markdown));
        let extra_tags: [Vec<String>; 2] = [Vec::new(), Vec::new()];
        Self {
            info: LibraryInfo {
                root: PathBuf::from("demo://fullfold-example-library"),
                id: "lib_web_demo".to_string(),
                name: crate::i18n::t("Fullfold 演示图库").to_string(),
            },
            data: Mutex::new(DemoData {
                items,
                folders: build_folders(),
                markdown,
                asset_files: HashMap::new(),
                thumb_files: HashMap::new(),
                snapshots: HashMap::new(),
                extra_tags,
                next_folder: 7,
            }),
        }
    }
}

mod backend;
pub(crate) mod showcase;
pub(crate) use showcase::is_demo_asset_url;
