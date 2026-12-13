//! FakeBackend：一万条确定性假数据，支撑界面线在核心库就绪前独立开发。
//!
//! 行为语义与 `docs/CORE-API.md` 一致；数据全在内存，不做任何磁盘读写。
//! 集成时用真实现替换，界面代码不动。

use std::path::PathBuf;
use std::sync::Mutex;

use crate::api::*;

const TAG_POOL: &[&str] = &[
    "风景", "人像", "建筑", "旅行", "美食", "夜景", "插画", "灵感", "截图", "壁纸", "植物",
    "城市", "室内", "海报", "字体", "参考", "摄影", "色彩", "纹理", "科技",
];

const TITLE_ADJ: &[&str] = &[
    "晨光", "暮色", "雨后", "午后", "初雪", "夏夜", "旧城", "海边", "山谷", "街角", "窗边",
    "光影", "静谧", "远山", "浅滩",
];

const TITLE_NOUN: &[&str] = &[
    "咖啡馆", "小巷", "灯塔", "花房", "书桌", "天台", "渡口", "石阶", "木屋", "海岸线",
    "市集", "走廊", "庭院", "车站", "湖面",
];

const NOTE_POOL: &[&str] = &[
    "配色舒服，留作色板参考。",
    "这个构图可以用于首页头图。",
    "字体搭配值得记录。",
    "氛围感很好，低饱和蓝灰。",
    "后期可尝试同类调色。",
    "来自设计周现场，做海报参考。",
];

const DIMS: &[(u32, u32)] = &[
    (2016, 2016),
    (3040, 2016),
    (2016, 3040),
    (1440, 2016),
    (3840, 2160),
    (1080, 1920),
    (2400, 1600),
    (1600, 2400),
    (1200, 800),
    (800, 1200),
    (4000, 2250),
    (3024, 4032),
];

const EXTS: &[(&str, u32)] = &[("jpg", 60), ("png", 25), ("webp", 10), ("gif", 5)];

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: u32) -> bool {
        (self.next() % 100) < percent as u64
    }
}

fn hsl_to_hex(h: f32, s: f32, l: f32) -> String {
    let h = (h.rem_euclid(360.0)) / 360.0;
    let s = s.clamp(0., 1.);
    let l = l.clamp(0., 1.);
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let f = |t: f32| {
        let t = t.rem_euclid(1.0);
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v * 255.0).round().clamp(0., 255.) as u32
    };
    format!("#{:02X}{:02X}{:02X}", f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0))
}

fn palette_for(rng: &mut Rng) -> Vec<String> {
    let base = (rng.next() % 360) as f32;
    let mut out = Vec::with_capacity(8);
    // 主色 + 邻近色 + 一个对比色，模拟提取出的 8 色
    let offsets = [0.0, 18.0, 36.0, 60.0, 180.0, 200.0, 320.0, 340.0];
    for (i, off) in offsets.iter().enumerate() {
        let sat = 0.35 + (rng.next() % 25) as f32 / 100.0;
        let light = if i == 0 { 0.52 } else { 0.34 + (rng.next() % 28) as f32 / 100.0 };
        out.push(hsl_to_hex(base + off, sat, light));
    }
    out
}

/// unix 毫秒 → (年, 月, 日, 时, 分)，UTC。
pub fn civil_from_ms(ms: i64) -> (i32, u32, u32, u32, u32) {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400) as u32;
    let (hour, minute) = (rem / 3600, (rem % 3600) / 60);

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (y as i32, m, d, hour, minute)
}

pub fn fmt_date_cn(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_millis_opt(ms).single() {
        Some(dt) => dt.format("%Y年%-m月%-d日").to_string(),
        None => {
            let (y, m, d, _, _) = civil_from_ms(ms);
            format!("{y}年{m}月{d}日")
        }
    }
}

pub fn fmt_datetime_cn(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_millis_opt(ms).single() {
        Some(dt) => dt.format("%Y年%-m月%-d日 %H:%M").to_string(),
        None => {
            let (y, m, d, hh, mm) = civil_from_ms(ms);
            format!("{y}年{m}月{d}日 {hh:02}:{mm:02}")
        }
    }
}

pub fn fmt_size(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else {
        format!("{} KB", (bytes / 1024).max(1))
    }
}

pub fn fmt_num(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

struct FakeData {
    items: Vec<Item>,
    folders: Vec<Folder>,
    next_folder: u64,
    next_item: u64,
}

pub struct FakeBackend {
    info: LibraryInfo,
    data: Mutex<FakeData>,
}

impl FakeBackend {
    pub fn new_seeded(n: usize) -> Self {
        let mut rng = Rng::new(0x7A_55_1A_c0_de_1234);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(1_760_000_000_000);

        let folders = vec![
            Folder { id: "fld_01".into(), name: "灵感".into(), parent: None, color: None, item_count: 0 },
            Folder { id: "fld_02".into(), name: "旅行".into(), parent: None, color: None, item_count: 0 },
            Folder { id: "fld_03".into(), name: "日本".into(), parent: Some("fld_02".into()), color: None, item_count: 0 },
            Folder { id: "fld_04".into(), name: "欧洲".into(), parent: Some("fld_02".into()), color: None, item_count: 0 },
            Folder { id: "fld_05".into(), name: "设计参考".into(), parent: None, color: None, item_count: 0 },
            Folder { id: "fld_06".into(), name: "UI".into(), parent: Some("fld_05".into()), color: None, item_count: 0 },
            Folder { id: "fld_07".into(), name: "品牌".into(), parent: Some("fld_05".into()), color: None, item_count: 0 },
            Folder { id: "fld_08".into(), name: "摄影".into(), parent: None, color: None, item_count: 0 },
            Folder { id: "fld_09".into(), name: "海报".into(), parent: None, color: None, item_count: 0 },
            Folder { id: "fld_10".into(), name: "截图".into(), parent: None, color: None, item_count: 0 },
        ];
        let leaf_folders = [
            "fld_01", "fld_03", "fld_04", "fld_06", "fld_07", "fld_08", "fld_09", "fld_10",
        ];

        let mut items = Vec::with_capacity(n);
        for i in 0..n {
            let mut tags = Vec::new();
            if !rng.chance(8) {
                let count = rng.below(4);
                for _ in 0..count {
                    let t = TAG_POOL[rng.below(TAG_POOL.len())];
                    if !tags.iter().any(|x: &String| x == t) {
                        tags.push(t.to_string());
                    }
                }
            }
            let mut item_folders = Vec::new();
            if !rng.chance(15) {
                let count = 1 + rng.below(2);
                for _ in 0..count {
                    let f = leaf_folders[rng.below(leaf_folders.len())];
                    if !item_folders.iter().any(|x: &String| x == f) {
                        item_folders.push(f.to_string());
                    }
                }
            }
            let (w, h) = DIMS[rng.below(DIMS.len())];
            let mut ext = "jpg";
            let roll = rng.below(100) as u32;
            let mut acc = 0;
            for (e, weight) in EXTS {
                acc += weight;
                if roll < acc {
                    ext = e;
                    break;
                }
            }
            let title = format!(
                "{}的{}{:04}",
                TITLE_ADJ[rng.below(TITLE_ADJ.len())],
                TITLE_NOUN[rng.below(TITLE_NOUN.len())],
                i + 1
            );
            let original = match ext {
                "jpg" => format!("IMG_{:05}.jpg", 1000 + i),
                "png" => format!("shot-{:05}.png", 2000 + i),
                "webp" => format!("web-{:05}.webp", 3000 + i),
                _ => format!("anim_{:05}.gif", 4000 + i),
            };
            let added_at = now - (n as i64 - i as i64) * 21 * 60_000 - rng.below(9 * 60_000) as i64;
            let note = if rng.chance(15) {
                NOTE_POOL[rng.below(NOTE_POOL.len())].to_string()
            } else {
                String::new()
            };
            let sha: String = {
                let mut s = String::with_capacity(64);
                let mut r = Rng::new(0x9E37_79B9_7F4A_7C15 ^ (i as u64 + 1));
                for _ in 0..4 {
                    s.push_str(&format!("{:016x}", r.next()));
                }
                s
            };
            let source_path = Some(format!("C:\\Users\\demo\\Pictures\\{original}"));
            let source_url = if rng.chance(6) {
                Some(format!("https://example.com/p/{}", 10_000 + i))
            } else {
                None
            };

            items.push(Item {
                id: format!("cap_{:026x}", i + 1),
                title,
                note,
                tags,
                folders: item_folders,
                favorite: rng.chance(12),
                kind: ItemKind::Image,
                status: ItemStatus::Filed,
                added_at,
                original_filename: original,
                ext: ext.to_string(),
                bytes: 120_000 + (rng.next() % 7_000_000),
                width: w,
                height: h,
                sha256: sha,
                palette: palette_for(&mut rng),
                source_path,
                source_url,
                author: None,
                published_at: None,
                excerpt: None,
                reading_min: 0,
                duration_ms: 0,
                expected_bytes: None,
                cover: None,
                inline_images: Vec::new(),
                // 约三分之一素材带站点图标，用于界面两态演示；图标指向仓库内的占位资源。
                site_icon: rng
                    .chance(35)
                    .then(|| "files/site-icon.png".to_string()),
                render: None,
                read: false,
                read_progress: 0.0,
                highlights: Vec::new(),
                failed_images: Vec::new(),
                failed_images_dismissed: false,
                deleted_at: None,
                quiet_doc: None,
            });
        }

        Self {
            info: LibraryInfo {
                root: PathBuf::from("C:\\Users\\demo\\Pictures\\FullfoldDemo"),
                id: "lib_fake_0001".into(),
                name: "示范图库".into(),
            },
            data: Mutex::new(FakeData {
                items,
                folders,
                next_folder: 11,
                next_item: n as u64 + 1,
            }),
        }
    }

    /// 模拟导入：追加 n 条新素材（导入进度条的界面演示用）。
    pub fn add_fake_items(&self, n: usize) -> usize {
        let mut data = self.data.lock().unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let mut rng = Rng::new(data.next_item ^ 0xF00D);
        for i in 0..n {
            let k = data.next_item + i as u64;
            let (w, h) = DIMS[rng.below(DIMS.len())];
            data.items.push(Item {
                id: format!("cap_{:026x}", k),
                title: format!("导入素材 {k:04}"),
                note: String::new(),
                tags: Vec::new(),
                folders: Vec::new(),
                favorite: false,
                kind: ItemKind::Image,
                status: ItemStatus::Filed,
                added_at: now,
                original_filename: format!("import_{k}.png"),
                ext: "png".into(),
                bytes: 300_000 + (rng.next() % 2_000_000),
                width: w,
                height: h,
                sha256: format!("{:064x}", rng.next()),
                palette: palette_for(&mut rng),
                source_path: None,
                source_url: None,
                author: None,
                published_at: None,
                excerpt: None,
                reading_min: 0,
                duration_ms: 0,
                expected_bytes: None,
                cover: None,
                inline_images: Vec::new(),
                site_icon: None,
                render: None,
                read: false,
                read_progress: 0.0,
                highlights: Vec::new(),
                failed_images: Vec::new(),
                failed_images_dismissed: false,
                deleted_at: None,
                quiet_doc: None,
            });
        }
        data.next_item += n as u64;
        n
    }

    fn descendants(folders: &[Folder], root: &str) -> Vec<String> {
        let mut out = vec![root.to_string()];
        let mut frontier = vec![root.to_string()];
        while let Some(pid) = frontier.pop() {
            for f in folders {
                if f.parent.as_deref() == Some(pid.as_str()) {
                    out.push(f.id.clone());
                    frontier.push(f.id.clone());
                }
            }
        }
        out
    }

    fn color_near(hex_a: &str, hex_b: &str) -> bool {
        let parse = |s: &str| -> Option<(i32, i32, i32)> {
            let h = s.trim_start_matches('#');
            if h.len() != 6 {
                return None;
            }
            Some((
                i32::from_str_radix(&h[0..2], 16).ok()?,
                i32::from_str_radix(&h[2..4], 16).ok()?,
                i32::from_str_radix(&h[4..6], 16).ok()?,
            ))
        };
        match (parse(hex_a), parse(hex_b)) {
            (Some(a), Some(b)) => {
                let d2 = (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2) + (a.2 - b.2).pow(2);
                d2 <= 70 * 70
            }
            _ => false,
        }
    }

    fn matches(item: &Item, filter: &Filter, folders: &[Folder]) -> bool {
        let trashed = item.deleted_at.is_some();
        if filter.trashed != trashed {
            return false;
        }
        if filter.favorite && !item.favorite {
            return false;
        }
        if filter.uncategorized && !item.folders.is_empty() {
            return false;
        }
        if filter.untagged && !item.tags.is_empty() {
            return false;
        }
        if !filter.tags.is_empty() {
            let low: Vec<String> = item.tags.iter().map(|t| t.to_lowercase()).collect();
            if !filter.tags.iter().all(|t| low.contains(&t.to_lowercase())) {
                return false;
            }
        }
        if !filter.folders.is_empty() {
            let mut allowed: Vec<String> = Vec::new();
            for f in &filter.folders {
                allowed.extend(Self::descendants(folders, f));
            }
            if !item.folders.iter().any(|f| allowed.contains(f)) {
                return false;
            }
        }
        if !filter.exts.is_empty() && !filter.exts.contains(&item.ext) {
            return false;
        }
        if !filter.colors.is_empty()
            && !filter
                .colors
                .iter()
                .any(|c| item.palette.iter().any(|p| Self::color_near(p, c)))
        {
            return false;
        }
        if !filter.text.trim().is_empty() {
            let q = filter.text.to_lowercase();
            let hit = item.title.to_lowercase().contains(&q)
                || item.note.to_lowercase().contains(&q)
                || item.original_filename.to_lowercase().contains(&q)
                || item.tags.iter().any(|t| t.to_lowercase().contains(&q))
                || item
                    .source_url
                    .as_deref()
                    .map(|u| u.to_lowercase().contains(&q))
                    .unwrap_or(false);
            if !hit {
                return false;
            }
        }
        true
    }
}

impl Backend for FakeBackend {
    fn info(&self) -> LibraryInfo {
        self.info.clone()
    }

    fn counts(&self) -> Result<Counts> {
        let data = self.data.lock().unwrap();
        let mut counts = Counts::default();
        for item in &data.items {
            if item.deleted_at.is_some() {
                counts.trashed += 1;
                continue;
            }
            counts.all += 1;
            if item.favorite {
                counts.favorite += 1;
            }
            if item.folders.is_empty() {
                counts.uncategorized += 1;
            }
            if item.tags.is_empty() {
                counts.untagged += 1;
            }
        }
        Ok(counts)
    }

    fn query(&self, filter: &Filter, sort: Sort, offset: usize, limit: usize) -> Result<Page> {
        let data = self.data.lock().unwrap();
        let mut matched: Vec<&Item> = data
            .items
            .iter()
            .filter(|i| Self::matches(i, filter, &data.folders))
            .collect();
        matched.sort_by(|a, b| match sort {
            Sort::AddedDesc => b.added_at.cmp(&a.added_at),
            Sort::AddedAsc => a.added_at.cmp(&b.added_at),
            Sort::TitleAsc => a.title.cmp(&b.title),
            Sort::TitleDesc => b.title.cmp(&a.title),
            Sort::SizeDesc => b.bytes.cmp(&a.bytes),
            Sort::SizeAsc => a.bytes.cmp(&b.bytes),
        });
        let total = matched.len();
        let items = matched
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|i| ItemSummary {
                id: i.id.clone(),
                title: i.title.clone(),
                kind: i.kind,
                ext: i.ext.clone(),
                width: i.width,
                height: i.height,
                bytes: i.bytes,
                added_at: i.added_at,
                favorite: i.favorite,
                tags: i.tags.clone(),
                palette: i.palette.clone(),
                source_url: i.source_url.clone(),
                author: i.author.clone(),
                excerpt: i.excerpt.clone(),
                reading_min: i.reading_min,
                duration_ms: i.duration_ms,
                expected_bytes: None,
                read: i.read,
                highlight_count: i.highlights.len(),
                has_cover: i.cover.is_some(),
                platform: None,
                video_ready: false,
                site_icon: i
                    .site_icon
                    .as_ref()
                    .map(|_| {
                        // 假数据没有真实图库，用仓库内图标演示「有站点图标」状态。
                        PathBuf::from(concat!(
                            env!("CARGO_MANIFEST_DIR"),
                            "/../../assets/icons/fullfold-512.png"
                        ))
                    })
                    .filter(|path| path.is_file()),
            })
            .collect();
        Ok(Page { items, total })
    }

    fn item(&self, id: &ItemId) -> Result<Item> {
        let data = self.data.lock().unwrap();
        data.items
            .iter()
            .find(|i| &i.id == id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound(id.clone()))
    }

    fn exif(&self, id: &ItemId) -> Result<Exif> {
        let data = self.data.lock().unwrap();
        let item = data
            .items
            .iter()
            .find(|i| &i.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        // 用 id 哈希做确定性分布：约六成素材有 EXIF。
        let mut rng = Rng::new(0xA5A5_0000 ^ (item.added_at as u64) ^ (item.bytes & 0xFFFF));
        if !rng.chance(60) {
            return Ok(Exif::default());
        }
        let cameras = ["SONY α7 IV", "FUJIFILM X-T5", "Canon EOS R6", "NIKON Z f", "Apple iPhone 16 Pro"];
        let lenses = ["FE 24-70mm F2.8 GM II", "XF 33mm F1.4 R LM WR", "RF 50mm F1.8 STM", "NIKKOR Z 40mm F2"];
        let (y, m, d, hh, mm) = civil_from_ms(item.added_at);
        Ok(Exif {
            camera: Some(cameras[rng.below(cameras.len())].to_string()),
            lens: Some(lenses[rng.below(lenses.len())].to_string()),
            taken_at: Some(format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}")),
            iso: Some(*[100u32, 200, 400, 800, 1600].get(rng.below(5)).unwrap()),
            aperture: Some(["f/1.4", "f/1.8", "f/2.8", "f/4", "f/8"][rng.below(5)].to_string()),
            shutter: Some(["1/250 s", "1/500 s", "1/125 s", "1/60 s", "1/1000 s"][rng.below(5)].to_string()),
            focal: Some(["24 mm", "35 mm", "50 mm", "85 mm", "135 mm"][rng.below(5)].to_string()),
        })
    }

    fn import(
        &self,
        sources: Vec<ImportSource>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<ImportReport> {
        let total = sources.len();
        let mut report = ImportReport::default();
        for (i, source) in sources.into_iter().enumerate() {
            let filename = match source {
                ImportSource::Paths(paths) => {
                    paths.first().map(|p| {
                        p.file_name()
                            .map(|f| f.to_string_lossy().to_string())
                            .unwrap_or_else(|| "unknown".into())
                    })
                }
                ImportSource::Bytes { filename, .. } => Some(filename),
            };
            match filename {
                Some(name) => {
                    let n = self.add_fake_items(1);
                    let _ = name;
                    report.imported += n;
                }
                None => report
                    .failed
                    .push(("<empty>".into(), "FakeBackend 不支持".into())),
            }
            progress(ImportProgress {
                done: i + 1,
                total,
                current: String::new(),
                duplicates: report.duplicates,
                failed: report.failed.len(),
            });
        }
        Ok(report)
    }

    fn patch(&self, id: &ItemId, patch: &Patch) -> Result<Item> {
        let mut data = self.data.lock().unwrap();
        let item = data
            .items
            .iter_mut()
            .find(|i| &i.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        if let Some(title) = &patch.title {
            item.title = title.clone();
        }
        if let Some(note) = &patch.note {
            item.note = note.clone();
        }
        if let Some(tags) = &patch.tags {
            item.tags = tags.iter().map(|t| t.to_lowercase()).collect();
            item.tags.sort();
            item.tags.dedup();
        }
        for t in &patch.add_tags {
            let t = t.to_lowercase();
            if !item.tags.contains(&t) {
                item.tags.push(t);
            }
        }
        item.tags.retain(|t| !patch.remove_tags.iter().any(|r| r.to_lowercase() == *t));
        if let Some(folders) = &patch.folders {
            item.folders = folders.clone();
        } else {
            if !patch.remove_folders.is_empty() {
                item.folders.retain(|f| !patch.remove_folders.contains(f));
            }
            for f in &patch.add_folders {
                if !item.folders.contains(f) {
                    item.folders.push(f.clone());
                }
            }
        }
        // 与核心层一致：收件箱条目入夹即整理。
        let moved_into_folder = patch
            .folders
            .as_ref()
            .is_some_and(|folders| !folders.is_empty())
            || !patch.add_folders.is_empty();
        if moved_into_folder && patch.status.is_none() && item.status == ItemStatus::Inbox {
            item.status = ItemStatus::Filed;
        }
        if let Some(status) = patch.status {
            item.status = status;
        }
        if let Some(favorite) = patch.favorite {
            item.favorite = favorite;
        }
        if let Some(url) = &patch.source_url {
            let trimmed = url.trim();
            item.source_url = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        if patch.clear_failed_images {
            item.failed_images.clear();
            item.failed_images_dismissed = true;
        }
        Ok(item.clone())
    }

    fn patch_many(&self, ids: &[ItemId], patch: &Patch) -> Result<()> {
        for id in ids {
            self.patch(id, patch)?;
        }
        Ok(())
    }

    fn trash(&self, ids: &[ItemId]) -> Result<()> {
        let mut data = self.data.lock().unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        for item in data.items.iter_mut() {
            if ids.contains(&item.id) && item.deleted_at.is_none() {
                item.deleted_at = Some(now);
            }
        }
        Ok(())
    }

    fn restore(&self, ids: &[ItemId]) -> Result<()> {
        let mut data = self.data.lock().unwrap();
        for item in data.items.iter_mut() {
            if ids.contains(&item.id) {
                item.deleted_at = None;
            }
        }
        Ok(())
    }

    fn purge(&self, ids: &[ItemId]) -> Result<usize> {
        let mut data = self.data.lock().unwrap();
        let before = data.items.len();
        data.items
            .retain(|i| !(i.deleted_at.is_some() && ids.contains(&i.id)));
        Ok(before - data.items.len())
    }

    fn empty_trash(&self) -> Result<usize> {
        let mut data = self.data.lock().unwrap();
        let before = data.items.len();
        data.items.retain(|i| i.deleted_at.is_none());
        Ok(before - data.items.len())
    }

    fn tags(&self) -> Result<Vec<TagCount>> {
        let data = self.data.lock().unwrap();
        let mut map: std::collections::BTreeMap<String, usize> = Default::default();
        for item in &data.items {
            if item.deleted_at.is_some() {
                continue;
            }
            for t in &item.tags {
                *map.entry(t.clone()).or_insert(0) += 1;
            }
        }
        let mut v: Vec<TagCount> = map
            .into_iter()
            .map(|(name, count)| TagCount { name, count })
            .collect();
        v.sort_by(|a, b| b.count.cmp(&a.count).then(a.name.cmp(&b.name)));
        Ok(v)
    }

    fn folders(&self) -> Result<Vec<Folder>> {
        let data = self.data.lock().unwrap();
        let mut folders = data.folders.clone();
        for f in folders.iter_mut() {
            f.item_count = data
                .items
                .iter()
                .filter(|i| i.deleted_at.is_none() && i.folders.contains(&f.id))
                .count();
        }
        Ok(folders)
    }

    fn create_folder(&self, name: &str, parent: Option<&FolderId>) -> Result<Folder> {
        let mut data = self.data.lock().unwrap();
        let id = format!("fld_{:02}", data.next_folder);
        data.next_folder += 1;
        let folder = Folder {
            id,
            name: name.to_string(),
            parent: parent.cloned(),
            color: None,
            item_count: 0,
        };
        data.folders.push(folder.clone());
        Ok(folder)
    }

    fn rename_folder(&self, id: &FolderId, name: &str) -> Result<Folder> {
        let mut data = self.data.lock().unwrap();
        let folder = data
            .folders
            .iter_mut()
            .find(|f| &f.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        folder.name = name.to_string();
        Ok(folder.clone())
    }

    fn set_folder_color(&self, id: &FolderId, color: Option<&str>) -> Result<Folder> {
        let color = normalize_folder_color(color)?;
        let mut data = self.data.lock().unwrap();
        let folder = data
            .folders
            .iter_mut()
            .find(|f| &f.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        folder.color = color;
        Ok(folder.clone())
    }

    fn delete_folder(&self, id: &FolderId) -> Result<()> {
        let mut data = self.data.lock().unwrap();
        data.folders.retain(|f| &f.id != id);
        for item in data.items.iter_mut() {
            item.folders.retain(|f| f != id);
        }
        Ok(())
    }

    fn move_folder(&self, id: &FolderId, new_parent: Option<&FolderId>) -> Result<Folder> {
        let mut data = self.data.lock().unwrap();
        let folder = data
            .folders
            .iter_mut()
            .find(|f| &f.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        folder.parent = new_parent.cloned();
        Ok(folder.clone())
    }

    fn thumbnail(&self, _id: &ItemId, _px: u32) -> Result<PathBuf> {
        Err(CoreError::Unsupported("FakeBackend 不生成缩略图".into()))
    }

    fn original_path(&self, _id: &ItemId) -> Result<PathBuf> {
        Err(CoreError::Unsupported("FakeBackend 无本地原图文件".into()))
    }

    fn rescan(&self, progress: &mut dyn FnMut(ImportProgress)) -> Result<()> {
        let data = self.data.lock().unwrap();
        let total = data.items.len();
        progress(ImportProgress {
            done: total,
            total,
            current: String::new(),
            duplicates: 0,
            failed: 0,
        });
        Ok(())
    }

    fn save_capture(
        &self,
        _payload: &CapturePayload,
        _progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport> {
        Err(CoreError::Unsupported(
            "FakeBackend 不支持浏览器捕获".into(),
        ))
    }

    fn article(&self, _id: &ItemId) -> Result<ArticleDoc> {
        Err(CoreError::Unsupported(
            "FakeBackend 不支持文章".into(),
        ))
    }

    fn export_quiet(&self, _id: &ItemId) -> Result<QuietExport> {
        Err(CoreError::Unsupported(
            "FakeBackend 不支持 Quiet 导出".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::FakeBackend;
    use crate::api::{Backend, CoreError};

    #[test]
    fn set_folder_color_rejects_invalid_values_and_normalizes() {
        let backend = FakeBackend::new_seeded(1);
        let folder = backend.create_folder("配色", None).unwrap();

        let updated = backend
            .set_folder_color(&folder.id, Some("#3b82f6"))
            .unwrap();
        assert_eq!(updated.color.as_deref(), Some("#3B82F6"), "写入时统一大写");

        let err = backend
            .set_folder_color(&folder.id, Some("#zzzzzz"))
            .unwrap_err();
        assert!(
            matches!(err, CoreError::Unsupported(_)),
            "FakeBackend 必须与真后端一样拒绝非法颜色"
        );

        let after = backend
            .folders()
            .unwrap()
            .into_iter()
            .find(|f| f.id == folder.id)
            .unwrap();
        assert_eq!(
            after.color.as_deref(),
            Some("#3B82F6"),
            "拒绝后不能改掉已有颜色"
        );
    }
}
