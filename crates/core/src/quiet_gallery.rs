//! Quiet 图库：只读扫描 Quiet 库里的图片资产与文档引用，建立「图片 → 所属文档」映射。
//!
//! 只在 Fullfold 侧维护可重建的索引缓存（调用方给出缓存路径），绝不写入 Quiet 库：
//! - 遍历库内 `.xml` / `.md` 文档，提取图片引用并解析到库内资产；
//! - 收齐 `.assets/` 下全部图片（一张不丢），未被任何文档引用或解析不到归属的进「未归类」；
//! - 按文档 mtime + 大小做增量：没变的文档不重新解析；
//! - 不设图片数量上限；扫描过程按阶段回报进度，回调返回 false 即取消（不留半成品缓存）。

#[cfg(not(target_family = "wasm"))]
use std::collections::BTreeMap;
use std::collections::HashMap;
#[cfg(not(target_family = "wasm"))]
use std::path::Component;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[cfg(not(target_family = "wasm"))]
use crate::api::{CoreError, Result};

/// Eagle 图库清单文件名（位于 `.library` 根目录）；与 `eagle_library` 共用同一常量。
pub const EAGLE_METADATA_FILE: &str = "metadata.json";
/// Eagle 图库条目容器目录名（位于 `.library` 根目录）。
pub const EAGLE_IMAGES_DIR: &str = "images";

/// 认作图片的扩展名（小写，不含点）。
pub const IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "ico", "svg", "avif", "apng",
    "heic",
];

/// 认作视频的扩展名（小写，不含点）；外部文件夹与 Apple 照片只读源共用这一份清单。
pub const VIDEO_EXTS: &[&str] = &[
    "mp4", "m4v", "mov", "webm", "mkv", "avi", "3gp",
];

/// 是否是视频扩展名（大小写不敏感）。
pub fn is_video_ext(ext: &str) -> bool {
    let lower = ext.to_ascii_lowercase();
    VIDEO_EXTS.contains(&lower.as_str())
}

/// 毫秒时长 → `m:ss` / `h:mm:ss` 角标文案；未知或 0 返回 `None`。
pub fn format_duration_ms(duration_ms: u64) -> Option<String> {
    if duration_ms == 0 {
        return None;
    }
    let total = duration_ms / 1000;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        Some(format!("{h}:{m:02}:{s:02}"))
    } else {
        Some(format!("{m}:{s:02}"))
    }
}

/// 单个文档读取上限；更大的文件不解析（仍计入文档总数）。
#[cfg(not(target_family = "wasm"))]
const MAX_DOC_BYTES: u64 = 32 * 1024 * 1024;

/// Quiet 库内的一张图片。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuietImage {
    /// 相对库根的路径，统一用 `/` 分隔，例如 `.assets/guides/a.png`。
    pub rel: String,
    /// 文件名（含扩展名）。
    pub name: String,
    /// 文件修改时间（Unix 毫秒）。
    pub mtime: i64,
    /// 文件字节大小。
    pub size: u64,
    /// 真实像素宽（头部解析；读不到为 0，排版按 1:1 兜底）。
    #[serde(default)]
    pub width: u32,
    /// 真实像素高（头部解析；读不到为 0，排版按 1:1 兜底）。
    #[serde(default)]
    pub height: u32,
    /// 是否为视频条目（外部文件夹 / Apple 照片只读源扫描出的视频）。
    #[serde(default)]
    pub is_video: bool,
    /// 是否为截屏（只读外部源元数据，如 PhotoKit `mediaSubtypes`）。
    #[serde(default)]
    pub is_screenshot: bool,
    /// 是否为实况照片（Apple 照片只读源 `PHAssetMediaSubtypePhotoLive`；视频恒为 false）。
    #[serde(default)]
    pub is_live_photo: bool,
    /// 视频时长（毫秒）；图片或未知为 0。
    #[serde(default)]
    pub duration_ms: u64,
    /// 是否个人收藏（Apple 照片「个人收藏」视图用）。
    #[serde(default)]
    pub favorite: bool,
    /// 只读外部源内部标识（如 Apple 照片的 localIdentifier）；普通本地文件为空。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_id: String,
    /// 只读外部源的来源标签（如 Eagle 标签）；仅展示/搜索，不写入 Fullfold 本地标签。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_tags: Vec<String>,
    /// 只读外部源的来源文件夹展示路径（如 Eagle 文件夹层次）；可为空。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_folder: String,
}

impl Default for QuietImage {
    fn default() -> Self {
        Self {
            rel: String::new(),
            name: String::new(),
            mtime: 0,
            size: 0,
            width: 0,
            height: 0,
            is_video: false,
            is_screenshot: false,
            is_live_photo: false,
            duration_ms: 0,
            favorite: false,
            source_id: String::new(),
            source_tags: Vec::new(),
            source_folder: String::new(),
        }
    }
}

/// Apple / iCloud 照片缩略图合成源路径前缀（不是真实磁盘路径，仅作后台任务去重键）。
pub const APPLE_PHOTO_SOURCE_PREFIX: &str = "apple-photo://";

impl QuietImage {
    /// 缩略图请求与缓存使用的来源键：普通文件用绝对路径，Apple 照片用稳定合成路径。
    pub fn thumb_source(&self, root: &Path) -> PathBuf {
        if self.is_apple_photo() {
            PathBuf::from(format!("{APPLE_PHOTO_SOURCE_PREFIX}{}", self.source_id))
        } else {
            self.abs_path(root)
        }
    }

    /// 图片的绝对磁盘路径（由库根拼出，Windows 上已剥离 `\\?\` 扩展前缀）。
    pub fn abs_path(&self, root: &Path) -> PathBuf {
        rel_to_path(root, &self.rel)
    }

    /// 扩展名（小写、不含点）。
    pub fn ext(&self) -> String {
        Path::new(&self.name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
    }

    /// 宽高比（宽/高）；尺寸未知时按 1.0（正方形）兜底。
    pub fn aspect(&self) -> f32 {
        if self.width > 0 && self.height > 0 {
            (self.width as f32 / self.height as f32).clamp(0.05, 20.0)
        } else {
            1.0
        }
    }

    /// 是否来自 Apple / iCloud 照片只读源（带 `source_id`）。
    pub fn is_apple_photo(&self) -> bool {
        !self.source_id.is_empty()
    }
}

/// 按文档分组的图片列表。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuietDocGroup {
    /// 文档相对库根的路径，例如 `Organize and find your notes/a.xml`。
    pub doc_rel: String,
    /// 文档标题（文件名去扩展名，Quiet 界面展示的就是它）。
    pub title: String,
    /// 文档所在文件夹（相对库根；库根下的文档为空串）。
    pub folder: String,
    /// 文档引用的图片（按引用出现顺序去重）。
    pub images: Vec<QuietImage>,
}

/// 一次扫描的完整结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuietGallery {
    /// 按（文件夹, 标题）排序的文档分组；无图片的文档不出现在这里。
    pub groups: Vec<QuietDocGroup>,
    /// 未被任何文档引用（或解析不到归属）的图片。
    pub uncategorized: Vec<QuietImage>,
    /// 入册图片总数（分组内去重 + 未归类）。
    pub total_images: usize,
    /// 库内文档总数。
    pub docs_total: usize,
}

/// 扫描阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanPhase {
    /// 遍历库内文件，收集文档与 `.assets` 资产。
    Walking,
    /// 解析文档图片引用（增量缓存命中的文档不重复解析）。
    ParsingDocs,
    /// 组装分组与未归类结果。
    Assembling,
}

/// 扫描进度快照；回调返回 `false` 表示用户取消。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanProgress {
    /// 当前阶段。
    pub phase: ScanPhase,
    /// 已发现的图片资产数。
    pub images: usize,
    /// 已处理的文档数（含缓存命中）。
    pub docs_done: usize,
    /// 已知的文档总数（遍历阶段为 0）。
    pub docs_total: usize,
}

/// 扫描统计（缓存命中情况，供测试与性能核对）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QuietScanStats {
    /// 本次真正重新解析的文档数（缓存未命中的数量）。
    pub docs_parsed: usize,
    /// 是否读取了上次的索引缓存。
    pub cache_loaded: bool,
}

/// 扫描结果 + 统计。
#[derive(Debug, Clone, Default)]
pub struct QuietScan {
    /// 分组与未归类结果。
    pub gallery: QuietGallery,
    /// 缓存统计。
    pub stats: QuietScanStats,
}

/// 是否是图片扩展名（大小写不敏感）。
pub fn is_image_ext(ext: &str) -> bool {
    let lower = ext.to_ascii_lowercase();
    IMAGE_EXTS.contains(&lower.as_str())
}

/// Quiet 图片缩略图的缓存键：规范化路径的 sha256（与图片内容无关，mtime 另行参与键）。
pub fn thumbnail_key(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    let canonical = strip_verbatim_path(
        &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()),
    );
    let mut text = canonical.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        text = text.to_ascii_lowercase();
    }
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// 扫描 Quiet 库根。
///
/// `cache_path` 为 `Some` 时读写增量缓存（通常放在 Fullfold 库的 `.fullfold/cache/` 下，
/// 可随时删除重建）；缓存的库根不一致或版本不认识时自动重新全量解析。
#[cfg(not(target_family = "wasm"))]
pub fn scan(root: &Path, cache_path: Option<&Path>) -> Result<QuietScan> {
    scan_with_progress(root, cache_path, |_| true)
}

/// 带进度回调与取消的扫描；回调返回 `false` 时立即停止并返回 `CoreError::Canceled`，
/// 不写缓存（下次打开仍走增量或全量，结果与取消前一致）。
#[cfg(not(target_family = "wasm"))]
pub fn scan_with_progress(
    root: &Path,
    cache_path: Option<&Path>,
    mut report: impl FnMut(&ScanProgress) -> bool,
) -> Result<QuietScan> {
    let root = strip_verbatim_path(
        &std::fs::canonicalize(root)
            .map_err(|e| CoreError::NotFound(format!("Quiet 库目录不可用（{}）：{e}", root.display())))?,
    );
    if !root.is_dir() {
        return Err(CoreError::NotFound(format!(
            "Quiet 库目录不存在：{}",
            root.display()
        )));
    }

    // 1) 遍历：收集文档与 .assets 图片资产（开始时与每 512 项回报一次进度并检查取消）。
    // 先读旧缓存：未变化的素材直接复用宽高，避免每次扫描重复打开文件读头部。
    let cache = load_cache(cache_path, &root);
    let cache_loaded = cache.is_some();
    let (old_docs, old_assets) = match cache {
        Some(file) => (file.docs, file.assets),
        None => (BTreeMap::new(), BTreeMap::new()),
    };
    let mut docs: Vec<(String, PathBuf, i64, u64)> = Vec::new();
    let mut assets: BTreeMap<String, QuietImage> = BTreeMap::new();
    let walking = |images: usize| ScanProgress {
        phase: ScanPhase::Walking,
        images,
        docs_done: 0,
        docs_total: 0,
    };
    if !report(&walking(0)) {
        return Err(CoreError::Canceled);
    }
    let mut seen = 0usize;
    for entry in walkdir::WalkDir::new(&root)
        .follow_links(false)
        .into_iter()
        .filter_entry(keep_entry)
        .flatten()
    {
        seen += 1;
        if seen % 512 == 0 && !report(&walking(assets.len())) {
            return Err(CoreError::Canceled);
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let Some(rel) = rel_string(&root, path) else {
            continue;
        };
        let in_assets = rel.starts_with(".assets/");
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if in_assets {
            if is_image_ext(&ext) {
                if let Some(meta) = entry.metadata().ok() {
                    let mtime = mtime_ms(&meta);
                    let size = meta.len();
                    let (width, height) = old_assets
                        .get(&rel)
                        .filter(|cached| cached.mtime == mtime && cached.size == size)
                        .map(|cached| (cached.width, cached.height))
                        .unwrap_or_else(|| {
                            crate::quiet_image_size::image_size(path).unwrap_or((0, 0))
                        });
                    assets.insert(
                        rel.clone(),
                        QuietImage {
                            name: path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                            rel,
                            mtime,
                            size,
                            width,
                            height,
                            is_video: false,
                            is_screenshot: false,
                            is_live_photo: false,
                            duration_ms: 0,
                            favorite: false,
                            source_id: String::new(),
                            source_tags: Vec::new(),
                            source_folder: String::new(),
                        },
                    );
                }
            }
        } else if matches!(ext.as_str(), "xml" | "md") {
            if let Ok(meta) = entry.metadata() {
                docs.push((rel, path.to_path_buf(), mtime_ms(&meta), meta.len()));
            }
        }
    }
    docs.sort_by(|a, b| a.0.cmp(&b.0));

    // 2) 全量收录：不设上限，资产索引按库内相对路径建立（避免 10 万级 canonicalize）。
    let asset_index = build_asset_index(&assets);

    // 3) 增量解析文档：mtime + 大小都没变的直接复用缓存引用（每 64 篇回报一次）。
    let mut new_docs: BTreeMap<String, CachedDoc> = BTreeMap::new();
    let mut doc_refs: Vec<(String, Vec<String>)> = Vec::new();
    let mut docs_parsed = 0usize;
    let docs_total = docs.len();
    for (done, (rel, path, mtime, size)) in docs.iter().enumerate() {
        if done % 64 == 0
            && !report(&ScanProgress {
                phase: ScanPhase::ParsingDocs,
                images: assets.len(),
                docs_done: done,
                docs_total,
            })
        {
            return Err(CoreError::Canceled);
        }
        let reused = old_docs.get(rel).filter(|c| c.mtime == *mtime && c.size == *size);
        let refs = match reused {
            Some(cached) => cached.refs.clone(),
            None => {
                docs_parsed += 1;
                parse_doc_refs(path, *size, &root, &asset_index)
            }
        };
        new_docs.insert(
            rel.clone(),
            CachedDoc {
                mtime: *mtime,
                size: *size,
                refs: refs.clone(),
            },
        );
        doc_refs.push((rel.clone(), refs));
    }
    // 4) 组装分组与未归类。
    if !report(&ScanProgress {
        phase: ScanPhase::Assembling,
        images: assets.len(),
        docs_done: docs_total,
        docs_total,
    }) {
        return Err(CoreError::Canceled);
    }
    let gallery = assemble_gallery(&assets, &doc_refs, docs_total);
    // 取消检查之后再落缓存：任何取消路径都不留半成品缓存。
    // 缓存同时保存资产元信息（rel/name/mtime/size/宽高）：下次启动首次进入仓库时
    // 可以不经文件系统遍历直接重建图库画面，后台再静默核对真实差异。
    if let Some(path) = cache_path {
        let file = CacheFile {
            version: CACHE_VERSION,
            root: root.to_string_lossy().into_owned(),
            docs: new_docs,
            assets,
        };
        let _ = crate::util::atomic_write_json(path, &file);
    }

    Ok(QuietScan {
        gallery,
        stats: QuietScanStats {
            docs_parsed,
            cache_loaded,
        },
    })
}

/// 由资产表与文档引用组装分组 / 未归类（纯函数；全量扫描与磁盘缓存预热共用）。
#[cfg(not(target_family = "wasm"))]
fn assemble_gallery(
    assets: &BTreeMap<String, QuietImage>,
    doc_refs: &[(String, Vec<String>)],
    docs_total: usize,
) -> QuietGallery {
    let mut referenced: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut groups: Vec<QuietDocGroup> = Vec::new();
    for (doc_rel, refs) in doc_refs {
        if refs.is_empty() {
            continue;
        }
        let images: Vec<QuietImage> = refs
            .iter()
            .filter_map(|rel| assets.get(rel))
            .cloned()
            .collect();
        if images.is_empty() {
            continue;
        }
        for image in &images {
            referenced.insert(image.rel.clone());
        }
        let path = Path::new(doc_rel);
        let title = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| doc_rel.clone());
        let folder = path
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        groups.push(QuietDocGroup {
            doc_rel: doc_rel.clone(),
            title,
            folder,
            images,
        });
    }
    groups.sort_by(|a, b| {
        (a.folder.as_str(), a.title.as_str()).cmp(&(b.folder.as_str(), b.title.as_str()))
    });
    let uncategorized: Vec<QuietImage> = assets
        .values()
        .filter(|image| !referenced.contains(&image.rel))
        .cloned()
        .collect();
    let total_images = groups
        .iter()
        .flat_map(|g| g.images.iter())
        .map(|i| i.rel.as_str())
        .collect::<std::collections::HashSet<_>>()
        .len()
        + uncategorized.len();
    QuietGallery {
        groups,
        uncategorized,
        total_images,
        docs_total,
    }
}

/// 网页演示没有本机文件系统缓存：始终视为无缓存（首帧走骨架）。
#[cfg(target_family = "wasm")]
pub fn load_cached_gallery(
    _cache_path: &Path,
    _expected_root: &Path,
) -> Option<(PathBuf, QuietGallery)> {
    None
}

/// 从 DocxXML 文本提取所有 `<img src="…">` 的引用（保持出现顺序）。
pub fn extract_refs_from_xml(text: &str) -> Vec<String> {
    let mut refs = Vec::new();
    let lower = text.to_ascii_lowercase();
    let mut from = 0usize;
    while let Some(pos) = lower[from..].find("<img") {
        let start = from + pos;
        let rest = &text[start..];
        let end = rest.find('>').map(|i| start + i).unwrap_or(text.len());
        let tag = &text[start..end];
        if let Some(src) = xml_attr(tag, "src") {
            push_ref(&mut refs, src);
        }
        from = end.max(start + 4);
        if from >= text.len() {
            break;
        }
    }
    refs
}

/// 从 Markdown 文本提取图片引用：`![alt](dest)`、引用式 `![alt][id]`、正文内嵌 `<img>`；
/// 围栏代码块内的内容不算。
pub fn extract_refs_from_md(text: &str) -> Vec<String> {
    // 先收集引用定义（`[id]: dest`），供引用式图片使用。
    let mut defs: HashMap<String, String> = HashMap::new();
    let mut fence: Option<(char, usize)> = None;
    for raw_line in text.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some((fch, flen)) = fence {
            if is_closing_fence(line, fch, flen) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(line) {
            fence = Some(opened);
            continue;
        }
        if let Some((label, dest)) = parse_ref_definition(line) {
            defs.entry(normalize_label(&label)).or_insert(dest);
        }
    }

    let mut refs = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for raw_line in text.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some((fch, flen)) = fence {
            if is_closing_fence(line, fch, flen) {
                fence = None;
            }
            continue;
        }
        if let Some(opened) = opening_fence(line) {
            fence = Some(opened);
            continue;
        }
        // 行内 `<img src>`（HTML 残留）。
        for src in extract_refs_from_xml(line) {
            push_ref(&mut refs, src);
        }
        for image in scan_inline_images(line) {
            if let Some(label) = image.used_ref {
                if let Some(dest) = defs.get(&normalize_label(&label)) {
                    push_ref(&mut refs, dest.clone());
                }
            } else if let Some(dest) = image.dest {
                push_ref(&mut refs, clean_dest(&dest));
            }
        }
    }
    refs
}

/// 把引用解析成库内资产相对路径（`.assets/...`）；找不到返回 `None`。
///
/// 候选顺序：原文 → 百分号解码 → 反斜杠转义还原；相对路径先按文档所在目录解析，
/// 再按库根解析。返回的是资产索引里的规范相对路径。
#[cfg(not(target_family = "wasm"))]
fn resolve_to_asset(
    root: &Path,
    doc_dir: &Path,
    dest: &str,
    asset_index: &HashMap<String, String>,
) -> Option<String> {
    let trimmed = dest.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("data:")
        || lower.starts_with("mailto:")
    {
        return None;
    }
    // 带标题的写法：`路径 "标题"`（仅在没有尖括号包裹时尝试截断）。
    let mut bases: Vec<String> = Vec::new();
    let angle = trimmed
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .map(str::to_string);
    match angle {
        Some(inner) => bases.push(inner.trim().to_string()),
        None => {
            bases.push(trimmed.to_string());
            if let Some(cut) = cut_title_suffix(trimmed) {
                bases.push(cut);
            }
        }
    }
    let mut candidates: Vec<String> = Vec::new();
    for base in bases {
        let stripped = strip_file_scheme(&base);
        candidates.push(stripped.clone());
        let decoded = percent_decode(&stripped);
        if decoded != stripped {
            candidates.push(decoded);
        }
        let unescaped = unescape_markdown(&stripped);
        if unescaped != stripped {
            candidates.push(unescaped);
        }
    }
    for candidate in candidates {
        if candidate.trim().is_empty() {
            continue;
        }
        let candidate_path = Path::new(candidate.trim());
        let mut probes: Vec<PathBuf> = Vec::new();
        if candidate_path.is_absolute() {
            probes.push(candidate_path.to_path_buf());
        } else {
            probes.push(doc_dir.join(candidate_path));
            probes.push(root.join(candidate_path));
        }
        for probe in probes {
            let normalized = normalize_lexically(&strip_verbatim_path(&probe));
            let Some(rel) = rel_from_abs(root, &normalized) else {
                continue;
            };
            if let Some(hit) = asset_index.get(&asset_key(&rel)) {
                return Some(hit.clone());
            }
        }
    }
    None
}

#[cfg(not(target_family = "wasm"))]
#[derive(Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    root: String,
    docs: BTreeMap<String, CachedDoc>,
    /// 上次扫描的资产元信息：启动后首次进入仓库时据此直接重建画面，
    /// 不必等待完整文件系统遍历。缺失时视为旧缓存（版本号同时兜底）。
    #[serde(default)]
    assets: BTreeMap<String, QuietImage>,
}

#[cfg(not(target_family = "wasm"))]
const CACHE_VERSION: u32 = 2;

#[cfg(not(target_family = "wasm"))]
#[derive(Serialize, Deserialize, Clone)]
struct CachedDoc {
    mtime: i64,
    size: u64,
    refs: Vec<String>,
}

/// 缓存库根比较用的规范文本：先尽量取真实路径（消除 Windows 8.3 短路径差异），
/// 再剥 verbatim 前缀、统一 `/`、Windows 忽略大小写。
#[cfg(not(target_family = "wasm"))]
fn normalize_root_text(path: &Path) -> String {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = strip_verbatim_text(&canonical.to_string_lossy()).replace('\\', "/");
    let text = text.trim_end_matches('/');
    if cfg!(windows) {
        text.to_ascii_lowercase()
    } else {
        text.to_string()
    }
}

#[cfg(not(target_family = "wasm"))]
fn load_cache(path: Option<&Path>, root: &Path) -> Option<CacheFile> {
    let path = path?;
    let bytes = std::fs::read(path).ok()?;
    let file: CacheFile = serde_json::from_slice(&bytes).ok()?;
    if file.version != CACHE_VERSION
        || normalize_root_text(Path::new(&file.root)) != normalize_root_text(root)
    {
        return None;
    }
    Some(file)
}

/// 启动计数专用轻量统计：只数 `.assets` 下图片文件，不解析文档、不读文件头、不写缓存。
#[cfg(not(target_family = "wasm"))]
pub fn count_assets_lightweight(root: &Path) -> std::result::Result<usize, String> {
    let root = std::fs::canonicalize(root)
        .map_err(|e| format!("Quiet 库目录不可用（{}）：{e}", root.display()))?;
    let assets_root = root.join(".assets");
    if !assets_root.is_dir() {
        return Ok(0);
    }
    let mut count = 0usize;
    for entry in walkdir::WalkDir::new(&assets_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(keep_entry)
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let ext = entry
            .path()
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if is_image_ext(&ext) {
            count += 1;
        }
    }
    Ok(count)
}

/// 为一个纯目录外部仓库（Folder / Logseq / 思源 / 截图 / Telegram）落盘可删重建的图库索引缓存：
/// 仅记录资产元信息，不含文档引用；用于离线冷启动时保留上次列表，绝不写入源目录。
#[cfg(not(target_family = "wasm"))]
pub fn write_cached_gallery(
    cache_path: &Path,
    root: &Path,
    gallery: &QuietGallery,
) -> crate::api::Result<()> {
    let assets: BTreeMap<String, QuietImage> = gallery
        .uncategorized
        .iter()
        .chain(gallery.groups.iter().flat_map(|g| g.images.iter()))
        .map(|image| (image.rel.clone(), image.clone()))
        .collect();
    let file = CacheFile {
        version: CACHE_VERSION,
        root: root.to_string_lossy().into_owned(),
        docs: BTreeMap::new(),
        assets,
    };
    if let Some(parent) = cache_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::util::atomic_write_json(cache_path, &file)
}

/// 直接读取上次落盘的索引缓存，重建可立即渲染的图库（**不遍历文件系统**）。
///
/// 这是「启动后首次进入仓库秒开」的快速通道：缓存里已经存有资产元信息与文档引用，
/// 重建结果是纯内存组装；真实差异交给随后的后台增量扫描静默核对。
/// 缓存不存在、版本不认识或库根不一致时返回 `None`（调用方展示克制的骨架占位）。
#[cfg(not(target_family = "wasm"))]
pub fn load_cached_gallery(
    cache_path: &Path,
    expected_root: &Path,
) -> Option<(PathBuf, QuietGallery)> {
    let bytes = std::fs::read(cache_path).ok()?;
    let file: CacheFile = serde_json::from_slice(&bytes).ok()?;
    if file.version != CACHE_VERSION
        || normalize_root_text(Path::new(&file.root)) != normalize_root_text(expected_root)
    {
        return None;
    }
    let doc_refs: Vec<(String, Vec<String>)> = file
        .docs
        .iter()
        .map(|(rel, doc)| (rel.clone(), doc.refs.clone()))
        .collect();
    let gallery = assemble_gallery(&file.assets, &doc_refs, file.docs.len());
    Some((PathBuf::from(file.root), gallery))
}

/// 解析单篇文档的图片引用，并解析成库内资产相对路径（去重、保序）。
#[cfg(not(target_family = "wasm"))]
fn parse_doc_refs(
    path: &Path,
    size: u64,
    root: &Path,
    asset_index: &HashMap<String, String>,
) -> Vec<String> {
    if size > MAX_DOC_BYTES {
        return Vec::new();
    }
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let raw = if ext == "md" {
        extract_refs_from_md(&text)
    } else {
        extract_refs_from_xml(&text)
    };
    let doc_dir = path.parent().unwrap_or(root);
    let mut out: Vec<String> = Vec::new();
    for dest in raw {
        if let Some(rel) = resolve_to_asset(root, doc_dir, &dest, asset_index) {
            if !out.contains(&rel) {
                out.push(rel);
            }
        }
    }
    out
}

#[cfg(not(target_family = "wasm"))]
fn build_asset_index(assets: &BTreeMap<String, QuietImage>) -> HashMap<String, String> {
    let mut index = HashMap::with_capacity(assets.len());
    for rel in assets.keys() {
        index.insert(asset_key(rel), rel.clone());
    }
    index
}

/// 资产索引键：库内相对路径（Windows 大小写不敏感，统一小写）。
///
/// 不再对每张资产做 `canonicalize`：10 万张时会变成 10 万次设备路径解析，
/// 且把 10 万条绝对路径常驻内存。引用侧探针先词法规范化，再按库根前缀还原成相对路径。
#[cfg(not(target_family = "wasm"))]
fn asset_key(rel: &str) -> String {
    if cfg!(windows) {
        rel.to_ascii_lowercase()
    } else {
        rel.to_string()
    }
}

/// 绝对探针路径 → 库内相对路径（`/` 分隔）；在库外或前缀匹配不上返回 `None`。
#[cfg(not(target_family = "wasm"))]
fn rel_from_abs(root: &Path, path: &Path) -> Option<String> {
    let root_s = strip_verbatim_text(&root.to_string_lossy()).replace('\\', "/");
    let path_s = strip_verbatim_text(&path.to_string_lossy()).replace('\\', "/");
    let (root_c, path_c) = if cfg!(windows) {
        (root_s.to_ascii_lowercase(), path_s.to_ascii_lowercase())
    } else {
        (root_s, path_s)
    };
    let prefix = if root_c.ends_with('/') {
        root_c
    } else {
        format!("{root_c}/")
    };
    path_c.strip_prefix(&prefix).map(str::to_string)
}

/// 剥离 Windows `canonicalize` 返回的扩展前缀：`\\?\C:\x` → `C:\x`，
/// `\\?\UNC\server\share` → `\\server\share`；其它平台原样返回。
///
/// 不剥前缀会让资源管理器定位失败，也会让文档里的绝对路径引用对不上库根，
/// 图片因此掉进「未归类」。
pub fn strip_verbatim_text(text: &str) -> String {
    let mut normalized = text.replace('\\', "/");
    if let Some(rest) = normalized.strip_prefix("//?/") {
        let replacement = if rest
            .as_bytes()
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"UNC/"))
        {
            format!("//{}", &rest[4..])
        } else {
            rest.to_string()
        };
        normalized = replacement;
    }
    if text.contains('\\') {
        normalized.replace('/', "\\")
    } else {
        normalized
    }
}

/// 路径版本的前缀剥离（见 [`strip_verbatim_text`]）。
pub fn strip_verbatim_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if !text.starts_with(r"\\?\") && !text.starts_with("//?/") {
        return path.to_path_buf();
    }
    PathBuf::from(strip_verbatim_text(&text))
}

fn rel_to_path(root: &Path, rel: &str) -> PathBuf {
    let mut path = strip_verbatim_path(root);
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        path.push(part);
    }
    path
}

#[cfg(not(target_family = "wasm"))]
fn rel_string(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

#[cfg(not(target_family = "wasm"))]
fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 只保留库内文档与 `.assets` 资产；跳过 `.quiet`、`.git` 等隐藏目录与常见生成目录。
#[cfg(not(target_family = "wasm"))]
fn keep_entry(entry: &walkdir::DirEntry) -> bool {
    if entry.depth() == 0 {
        return true;
    }
    let name = entry.file_name().to_string_lossy();
    if name.starts_with('.') {
        return entry.file_type().is_dir() && name == ".assets";
    }
    if entry.file_type().is_dir() && matches!(name.as_ref(), "node_modules" | "target") {
        return false;
    }
    true
}

fn push_ref(refs: &mut Vec<String>, value: String) {
    let trimmed = value.trim();
    if !trimmed.is_empty() {
        refs.push(trimmed.to_string());
    }
}

/// 在标签文本里取属性值（`src="…"` / `src='…'`，允许等号周围空格）。
fn xml_attr<'a>(tag: &'a str, name: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut from = 0usize;
    while let Some(pos) = tag[from..].find(name) {
        let start = from + pos;
        let before_ok = start == 0
            || bytes
                .get(start - 1)
                .map(|b| b.is_ascii_whitespace())
                .unwrap_or(false);
        let mut i = start + name.len();
        while bytes.get(i).map(|b| b.is_ascii_whitespace()).unwrap_or(false) {
            i += 1;
        }
        if before_ok && bytes.get(i) == Some(&b'=') {
            i += 1;
            while bytes.get(i).map(|b| b.is_ascii_whitespace()).unwrap_or(false) {
                i += 1;
            }
            let quote = *bytes.get(i)?;
            if quote == b'"' || quote == b'\'' {
                let value_start = i + 1;
                if let Some(rel_end) = tag[value_start..].find(quote as char) {
                    return Some(tag[value_start..value_start + rel_end].to_string());
                }
                return None;
            }
        }
        from = start + name.len();
        if from >= tag.len() {
            break;
        }
    }
    None
}

#[derive(Debug)]
struct InlineImage {
    #[allow(dead_code)]
    alt: String,
    dest: Option<String>,
    used_ref: Option<String>,
}

/// 扫描一行里的图片语法，返回（alt, dest 或 引用标签）。
fn scan_inline_images(line: &str) -> Vec<InlineImage> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == b'!' && bytes[i + 1] == b'[' {
            // 转义的 `\![` 不算图片。
            if i > 0 && bytes[i - 1] == b'\\' {
                i += 2;
                continue;
            }
            let alt_start = i + 2;
            let mut j = alt_start;
            let mut depth = 1usize;
            while j < bytes.len() {
                match bytes[j] {
                    b'\\' if j + 1 < bytes.len() => j += 2,
                    b'[' => {
                        depth += 1;
                        j += 1;
                    }
                    b']' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                        j += 1;
                    }
                    _ => j += 1,
                }
            }
            if depth != 0 {
                break;
            }
            let alt = line[alt_start..j].to_string();
            let after = j + 1;
            if bytes.get(after) == Some(&b'(') {
                if let Some((dest, end)) = parse_inline_dest(line, after + 1) {
                    out.push(InlineImage {
                        alt,
                        dest: Some(dest),
                        used_ref: None,
                    });
                    i = end;
                    continue;
                }
            } else if bytes.get(after) == Some(&b'[') {
                // `![alt][label]` 或折叠式 `![alt][]`。
                if let Some(close) = line[after + 1..].find(']') {
                    let label = line[after + 1..after + 1 + close].trim();
                    let label = if label.is_empty() { alt.clone() } else { label.to_string() };
                    out.push(InlineImage {
                        alt,
                        dest: None,
                        used_ref: Some(label),
                    });
                    i = after + 1 + close + 1;
                    continue;
                }
            } else {
                // 快捷键式 `![label]`：只在有对应定义时才会命中，这里照样记录标签。
                out.push(InlineImage {
                    alt: alt.clone(),
                    dest: None,
                    used_ref: Some(alt),
                });
                i = after;
                continue;
            }
            i = after;
            continue;
        }
        i += 1;
    }
    out
}

/// 从 `(` 之后解析到配对的 `)`；返回（去重后的目标, 结束位置）。
fn parse_inline_dest(line: &str, start: usize) -> Option<(String, usize)> {
    let bytes = line.as_bytes();
    let mut i = start;
    let mut depth = 1usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if i + 1 < bytes.len() => i += 2,
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    let inner = line[start..i].trim().to_string();
                    return Some((inner, i + 1));
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

/// `[label]: dest "title"` 引用定义；返回（label, dest）。
fn parse_ref_definition(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let rest = trimmed.strip_prefix('[')?;
    let close = rest.find("]:")?;
    let label = rest[..close].trim().to_string();
    if label.is_empty() {
        return None;
    }
    let dest_part = rest[close + 2..].trim();
    if dest_part.is_empty() {
        return None;
    }
    let dest = if let Some(inner) = dest_part
        .strip_prefix('<')
        .and_then(|s| s.split('>').next())
    {
        inner.trim().to_string()
    } else {
        dest_part
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string()
    };
    if dest.is_empty() {
        return None;
    }
    Some((label, dest))
}

/// 去掉包裹的 `<>` 与尾随的 `"标题"`，保留含空格的原始路径。
fn clean_dest(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed.strip_prefix('<').and_then(|s| s.split('>').next()) {
        return inner.trim().to_string();
    }
    if let Some(cut) = cut_title_suffix(trimmed) {
        return cut;
    }
    trimmed.to_string()
}

/// `路径 "标题"` → 只取路径部分；找不到标题分隔返回 `None`。
fn cut_title_suffix(dest: &str) -> Option<String> {
    let bytes = dest.as_bytes();
    for i in 0..bytes.len().saturating_sub(1) {
        if bytes[i].is_ascii_whitespace() && matches!(bytes[i + 1], b'"' | b'\'') {
            if i > 0 {
                return Some(dest[..i].trim_end().to_string());
            }
        }
    }
    None
}

#[cfg(not(target_family = "wasm"))]
fn strip_file_scheme(dest: &str) -> String {
    if let Some(rest) = dest.strip_prefix("file://") {
        // `file:///C:/x` → `/C:/x` → `C:/x`
        let rest = rest.trim_start_matches('/');
        if cfg!(windows) && rest.len() > 1 && rest.as_bytes()[1] == b':' {
            return rest.to_string();
        }
        return format!("/{rest}");
    }
    dest.to_string()
}

/// 常见的百分号编码还原（路径里的其它 `%` 原样保留）。
#[cfg(not(target_family = "wasm"))]
fn percent_decode(dest: &str) -> String {
    if !dest.contains('%') {
        return dest.to_string();
    }
    let bytes = dest.as_bytes();
    let mut out = String::with_capacity(dest.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = dest.get(i + 1..i + 3).unwrap_or("");
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                if value.is_ascii() {
                    out.push(value as char);
                    i += 3;
                    continue;
                }
            }
        }
        let ch = dest[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Markdown 反斜杠转义还原（`\ `、`\(`、`\)`、`\[`、`\]`）。
#[cfg(not(target_family = "wasm"))]
fn unescape_markdown(dest: &str) -> String {
    if !dest.contains('\\') {
        return dest.to_string();
    }
    let mut out = String::with_capacity(dest.len());
    let mut chars = dest.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\'
            && let Some(&next) = chars.peek()
            && matches!(next, ' ' | '(' | ')' | '[' | ']' | '\\')
        {
            out.push(next);
            chars.next();
            continue;
        }
        out.push(ch);
    }
    out
}

fn normalize_label(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// 词法规范化（不触磁盘）：消除 `.` 与可消的 `..`。
#[cfg(not(target_family = "wasm"))]
fn normalize_lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(component.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn opening_fence(line: &str) -> Option<(char, usize)> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    let ch = *bytes.get(i)? as char;
    if ch != '`' && ch != '~' {
        return None;
    }
    let mut count = 0;
    while i + count < bytes.len() && bytes[i + count] as char == ch {
        count += 1;
    }
    if count < 3 || (ch == '`' && line[i + count..].contains('`')) {
        return None;
    }
    Some((ch, count))
}

fn is_closing_fence(line: &str, ch: char, min_len: usize) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    let mut count = 0;
    while i + count < bytes.len() && bytes[i + count] as char == ch {
        count += 1;
    }
    count >= min_len && line[i + count..].trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn xml_refs_extract_all_img_forms() {
        let xml = r#"<doc><p>x</p><img src=".assets/a.png" caption="说明"/><img alt="y" src='.assets/b.jpg'/></doc>"#;
        assert_eq!(
            extract_refs_from_xml(xml),
            vec![".assets/a.png".to_string(), ".assets/b.jpg".to_string()]
        );
        assert!(extract_refs_from_xml("<img src=\"https://x/y.png\"/>").len() == 1);
    }

    #[test]
    fn md_refs_cover_inline_reference_html_and_fences() {
        let md = concat!(
            "正文 ![a](.assets/a.png) 结束\n",
            "![b](<.assets/b c.png> \"标题\")\n",
            "![c][ref]\n\n[ref]: .assets/c.png\n",
            "![d](.assets/d.png)\n",
            "```md\n![no](.assets/skip.png)\n```\n",
            "<img src=\".assets/e.png\">\n",
            "行内代码 `![no](.assets/skip2.png)` 里的图片也算（不特殊处理）\n"
        );
        let refs = extract_refs_from_md(md);
        assert!(refs.contains(&".assets/a.png".to_string()));
        assert!(refs.contains(&".assets/b c.png".to_string()));
        assert!(refs.contains(&".assets/c.png".to_string()));
        assert!(refs.contains(&".assets/d.png".to_string()));
        assert!(refs.contains(&".assets/e.png".to_string()));
        assert!(!refs.contains(&".assets/skip.png".to_string()));
    }

    #[test]
    fn scan_builds_groups_and_uncategorized_with_cache() {
        let base = std::env::temp_dir().join(format!("fullfold_qg_scan_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("lib");
        let cache = base.join("cache/quiet-gallery.json");
        write(&root.join(".assets/a.png"), b"a");
        write(&root.join(".assets/sub/b.jpg"), b"b");
        write(&root.join(".assets/unused.gif"), b"g");
        write(&root.join(".assets/notes.md"), b"not image");
        write(&root.join(".quiet/objects/x.png"), b"ignored");
        write(
            &root.join("doc1.xml"),
            br#"<doc><img src=".assets/a.png"/><img src=".assets/sub/b.jpg"/></doc>"#,
        );
        write(
            &root.join("folder/doc2.md"),
            b"![x](../.assets/a.png)\n",
        );

        let first = scan(&root, Some(&cache)).unwrap();
        assert_eq!(first.gallery.total_images, 3);
        assert_eq!(first.gallery.uncategorized.len(), 1);
        assert_eq!(first.gallery.uncategorized[0].rel, ".assets/unused.gif");
        assert_eq!(first.gallery.groups.len(), 2);
        let doc1 = &first.gallery.groups[0];
        assert_eq!(doc1.title, "doc1");
        assert_eq!(doc1.folder, "");
        assert_eq!(doc1.images.len(), 2, "同一文档可引用多张，含子目录资产");
        let doc2 = &first.gallery.groups[1];
        assert_eq!(doc2.folder, "folder");
        assert_eq!(doc2.images[0].rel, ".assets/a.png", "相对路径要按文档目录消解 ..");
        assert!(first.stats.docs_parsed >= 2);

        // 第二次：文档与资产都没变，不应再解析正文。
        let second = scan(&root, Some(&cache)).unwrap();
        assert!(second.stats.cache_loaded);
        assert_eq!(second.stats.docs_parsed, 0, "增量缓存应跳过未变化文档");
        assert_eq!(second.gallery.groups, first.gallery.groups);

        // 改一篇文档：只重新解析这一篇。
        std::thread::sleep(std::time::Duration::from_millis(20));
        write(
            &root.join("doc1.xml"),
            br#"<doc><img src=".assets/unused.gif"/></doc>"#,
        );
        let third = scan(&root, Some(&cache)).unwrap();
        assert_eq!(third.stats.docs_parsed, 1);
        assert_eq!(
            third.gallery.uncategorized.len(),
            1,
            "b.jpg 不再被任何文档引用，应进未归类"
        );
        assert_eq!(third.gallery.uncategorized[0].rel, ".assets/sub/b.jpg");
        assert_eq!(third.gallery.groups[0].images[0].rel, ".assets/unused.gif");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn cached_gallery_rebuilds_for_instant_paint_and_checks_root() {
        let base = std::env::temp_dir().join(format!("fullfold_qg_preheat_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("lib");
        let cache = base.join("cache/quiet-gallery.json");
        write(&root.join(".assets/a.png"), b"a");
        write(&root.join(".assets/b.jpg"), b"b");
        write(&root.join(".assets/unused.gif"), b"g");
        write(
            &root.join("folder/doc.xml"),
            br#"<doc><img src="../.assets/a.png"/></doc>"#,
        );
        write(&root.join("doc.md"), b"![b](.assets/b.jpg)\n");

        let scanned = scan(&root, Some(&cache)).unwrap();
        assert!(scanned.stats.cache_loaded == false);
        // 磁盘缓存预热：完全等价于本次扫描结果，且不需要再遍历库目录。
        let (cached_root, cached) = load_cached_gallery(&cache, &root).expect("应命中磁盘缓存");
        assert_eq!(cached, scanned.gallery);
        assert!(
            cached_root.ends_with("lib"),
            "缓存应回传实际扫描根：{}",
            cached_root.display()
        );
        std::fs::remove_dir_all(&root).unwrap();
        let (_, after_delete) =
            load_cached_gallery(&cache, &cached_root).expect("目录消失也能先从缓存铺画面");
        assert_eq!(after_delete, scanned.gallery, "预热不应触碰文件系统遍历");

        // 库根不一致 / 未知版本：都按无缓存处理（首帧回骨架）。
        assert!(load_cached_gallery(&cache, &base.join("other")).is_none());
        let text = std::fs::read_to_string(&cache).unwrap();
        let old = text.replacen("\"version\": 2", "\"version\": 1", 1);
        assert_ne!(text, old, "测试应真的改到版本号");
        std::fs::write(&cache, old).unwrap();
        assert!(load_cached_gallery(&cache, &cached_root).is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn scan_keeps_all_images_beyond_legacy_limit() {
        // 旧实现按 IMAGE_LIMIT=5000 截断；现在必须全量收录。
        let base = std::env::temp_dir().join(format!("fullfold_qg_nolimit_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("lib");
        for i in 0..5201 {
            std::fs::create_dir_all(root.join(".assets")).unwrap();
            std::fs::write(root.join(format!(".assets/p{i:05}.png")), b"x").unwrap();
        }
        let outcome = scan(&root, None).unwrap();
        assert_eq!(outcome.gallery.total_images, 5201, "超过旧上限也必须全量收录");
        assert_eq!(outcome.gallery.uncategorized.len(), 5201);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn scan_reports_progress_and_cancels_without_cache() {
        let base = std::env::temp_dir().join(format!("fullfold_qg_cancel_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("lib");
        let cache = base.join("cache/quiet-gallery.json");
        for i in 0..3 {
            write(&root.join(format!(".assets/p{i}.png")), b"x");
            write(
                &root.join(format!("doc{i}.xml")),
                format!("<doc><img src=\".assets/p{i}.png\"/></doc>").as_bytes(),
            );
        }

        // 全量跑一遍：阶段顺序必须是 遍历 → 解析（回调至少各一次）→ 组装。
        let mut phases = Vec::new();
        let ok = scan_with_progress(&root, Some(&cache), |p| {
            if phases.last() != Some(&p.phase) {
                phases.push(p.phase);
            }
            true
        })
        .unwrap();
        assert_eq!(ok.gallery.total_images, 3);
        assert_eq!(
            phases,
            vec![ScanPhase::Walking, ScanPhase::ParsingDocs, ScanPhase::Assembling]
        );
        assert!(cache.exists(), "正常完成必须写增量缓存");

        // 解析阶段取消：返回 Canceled，且不写（覆盖）缓存文件。
        std::fs::remove_file(&cache).unwrap();
        let canceled = scan_with_progress(&root, Some(&cache), |p| {
            p.phase != ScanPhase::ParsingDocs
        });
        assert!(matches!(canceled, Err(CoreError::Canceled)));
        assert!(!cache.exists(), "取消不得留下半成品缓存");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn cached_dimensions_are_reused_until_mtime_or_size_changes() {
        use std::time::{Duration, SystemTime};

        let base = std::env::temp_dir().join(format!("fullfold_qg_dims_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("lib");
        let cache = base.join("cache/quiet-gallery.json");
        let path = root.join(".assets/a.png");
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let invalid = [b'x'; 40];
        write(&path, &invalid);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(t0)
            .unwrap();
        let first = scan(&root, Some(&cache)).unwrap();
        assert_eq!((first.gallery.uncategorized[0].width, first.gallery.uncategorized[0].height), (0, 0));

        // 内容换成合法 PNG 头部但 mtime / 大小未变：应复用缓存尺寸，不再读文件头。
        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png.extend_from_slice(&[0, 0, 0, 13]);
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&640u32.to_be_bytes());
        png.extend_from_slice(&480u32.to_be_bytes());
        png.resize(40, 0);
        write(&path, &png);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(t0)
            .unwrap();
        let second = scan(&root, Some(&cache)).unwrap();
        assert!(second.stats.cache_loaded);
        assert_eq!(
            (second.gallery.uncategorized[0].width, second.gallery.uncategorized[0].height),
            (0, 0),
            "未变化文件应复用缓存宽高"
        );

        // 仅 mtime 变化就必须重新读取。
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(t0 + Duration::from_secs(2))
            .unwrap();
        let third = scan(&root, Some(&cache)).unwrap();
        assert_eq!(
            (third.gallery.uncategorized[0].width, third.gallery.uncategorized[0].height),
            (640, 480)
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn lightweight_asset_count_matches_full_scan() {
        let base = std::env::temp_dir().join(format!("fullfold_qg_count_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("lib");
        write(&root.join(".assets/a.png"), b"a");
        write(&root.join(".assets/sub/b.jpg"), b"b");
        write(&root.join(".assets/notes.md"), b"n");
        write(&root.join(".assets/.hidden.png"), b"h");
        write(&root.join("doc.md"), b"![x](.assets/a.png)\n");
        let full = scan(&root, None).unwrap();
        assert_eq!(
            count_assets_lightweight(&root).unwrap(),
            full.gallery.total_images
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn missing_refs_and_external_paths_are_ignored() {
        let base = std::env::temp_dir().join(format!("fullfold_qg_missing_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("lib");
        write(&root.join(".assets/real.png"), b"x");
        write(
            &root.join("doc.xml"),
            concat!(
                "<doc><img src=\".assets/missing.png\"/>",
                "<img src=\"https://example.com/x.png\"/>",
                "<img src=\"/etc/passwd.png\"/></doc>"
            )
            .as_bytes(),
        );
        let result = scan(&root, None).unwrap();
        assert_eq!(result.gallery.groups.len(), 0);
        assert_eq!(result.gallery.uncategorized.len(), 1);
        assert_eq!(result.gallery.uncategorized[0].rel, ".assets/real.png");
        let _ = std::fs::remove_dir_all(&base);
    }
}
