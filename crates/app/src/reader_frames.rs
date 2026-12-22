//! 阅读区图片预处理缓存。
//!
//! GPUI 的图片解码会把 GIF/WebP/APNG 的全部帧一次性读入内存；正文里只要有一张
//! 长动图就可能占用数百 MB。这里在文章载入时把本地动图解码为**首帧 JPEG**，
//! 写入库内 `.fullfold/cache/reader-frames/`（旧库 `.tuxia` 同样由 core 的
//! `meta_dir` 兼容），TextView 的 `image_source` 命中后改用静态图。
//!
//! 同一机制也服务静态大图：Unsplash 等 8K 原图解码后可达约 180MB，远超阅读器的
//! 图片缓存预算。最大边超过 2048px 的本地静态图会生成一份 ≤1600px 的显示副本
//! （同样落在缓存目录，**绝不改写库里的原图**），TextView 只解码这份副本。
//!
//! 远程图片（`http(s)://`）在当前应用里没有 HttpClient，直接交给 GPUI 必然空白；
//! 这里为它们准备一张可见的占位图，提示与计数由阅读器负责。

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Component, Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, ImageReader, Rgba, RgbaImage};
use pulldown_cmark::{Event, Parser, Tag};

/// 静态图最大边超过该值就生成阅读用副本。
const STATIC_DISPLAY_THRESHOLD: u32 = 2048;
/// 阅读用副本的最大边。
const DISPLAY_MAX_EDGE: u32 = 1600;
/// 社交图集底部迷你缩略图条的最大边（48×36 展示槽位的 2x 显示足够，绝不加载完整原图）。
pub(crate) const SOCIAL_THUMB_MAX_EDGE: u32 = 128;
/// 阅读用 JPEG 副本质量。
const DISPLAY_JPEG_QUALITY: u8 = 84;
/// 社交图集迷你缩略图 JPEG 质量。
const SOCIAL_THUMB_JPEG_QUALITY: u8 = 82;
/// 远程图片占位图（浅灰卡片）的文件名。
const REMOTE_PLACEHOLDER: &str = "remote-placeholder.jpg";
/// 远程图片占位图的固定像素尺寸（与 `ensure_remote_placeholder` 保持一致）。
pub(crate) const REMOTE_PLACEHOLDER_SIZE: (u32, u32) = (640, 360);

/// 首帧缓存目录：`<库根>/.fullfold/cache/reader-frames`。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn cache_dir(library_root: &Path) -> PathBuf {
    fullfold_core::meta_dir(library_root)
        .join("cache")
        .join("reader-frames")
}

/// 网页演示没有磁盘缓存。
#[cfg(target_family = "wasm")]
pub(crate) fn cache_dir(library_root: &Path) -> PathBuf {
    library_root.join(".fullfold").join("cache").join("reader-frames")
}

/// 解码百分号编码（`%20` 等），非法序列原样保留。
pub(crate) fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| -> Option<u8> {
                match b {
                    b'0'..=b'9' => Some(b - b'0'),
                    b'a'..=b'f' => Some(b - b'a' + 10),
                    b'A'..=b'F' => Some(b - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 轻量安全拼接（不访问磁盘）：percent-decode 后拒绝绝对路径与 `..`。
/// 供 UI 的 `image_source` 每帧调用，避免在主线程反复 canonicalize。
pub(crate) fn safe_local_join(dir: &Path, dest: &str) -> Option<PathBuf> {
    let decoded = percent_decode(dest);
    let rel = Path::new(&decoded);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        return None;
    }
    Some(dir.join(rel))
}

/// 严格解析正文里的本地图片路径：安全拼接后 canonicalize，
/// 校验最终文件确实位于条目目录内（含符号链接逃逸）。
pub(crate) fn safe_local_asset_path(dir: &Path, dest: &str) -> Option<PathBuf> {
    let joined = safe_local_join(dir, dest)?;
    let dir = dir.canonicalize().ok()?;
    let source = joined.canonicalize().ok()?;
    source.starts_with(&dir).then_some(source)
}

/// 严格解析正文里的本地图片路径（`safe_local_asset_path` 的语义别名）。
pub(crate) fn safe_local_image_path(dir: &Path, dest: &str) -> Option<PathBuf> {
    safe_local_asset_path(dir, dest)
}

/// 收集 Markdown 中所有本地图片目标（跳过 `http(s)://` 与 `data:`）。
pub(crate) fn collect_local_image_targets(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    for event in Parser::new(markdown) {
        if let Event::Start(Tag::Image { dest_url, .. }) = event {
            let dest = dest_url.trim();
            if dest.is_empty()
                || dest.contains("://")
                || dest.starts_with("data:")
                || dest.starts_with('#')
            {
                continue;
            }
            if !out.iter().any(|seen| seen == dest) {
                out.push(dest.to_string());
            }
        }
    }
    out
}

/// 收集 Markdown 中所有远程图片目标（`http://` / `https://` / 协议相对 `//`）。
///
/// 这些地址在桌面端没有网络加载器，必须显式记录并给占位图，不能静默丢给 GPUI。
pub(crate) fn collect_remote_image_targets(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    for event in Parser::new(markdown) {
        if let Event::Start(Tag::Image { dest_url, .. }) = event {
            let dest = dest_url.trim();
            let remote = dest.starts_with("http://")
                || dest.starts_with("https://")
                || dest.starts_with("//");
            if !remote {
                continue;
            }
            if !out.iter().any(|seen| seen == dest) {
                out.push(dest.to_string());
            }
        }
    }
    out
}

fn is_remote_image_dest(dest: &str) -> bool {
    dest.starts_with("http://") || dest.starts_with("https://") || dest.starts_with("//")
}

fn is_local_image_dest(dest: &str) -> bool {
    !dest.is_empty() && !dest.contains("://") && !dest.starts_with("data:") && !dest.starts_with('#')
}

/// 正文与模板图片目标合并后的本地图片列表（模板商品图同样走动图首帧/大图缩放与安全路径解析）。
pub(crate) fn collect_local_image_targets_with_extra(
    markdown: &str,
    extra_images: &[String],
) -> Vec<String> {
    let mut out = collect_local_image_targets(markdown);
    for raw in extra_images {
        let dest = raw.trim();
        if !is_local_image_dest(dest) {
            continue;
        }
        if !out.iter().any(|seen| seen == dest) {
            out.push(dest.to_string());
        }
    }
    out
}

/// 正文与模板图片目标合并后的远程图片列表。
pub(crate) fn collect_remote_image_targets_with_extra(
    markdown: &str,
    extra_images: &[String],
) -> Vec<String> {
    let mut out = collect_remote_image_targets(markdown);
    for raw in extra_images {
        let dest = raw.trim();
        if !is_remote_image_dest(dest) {
            continue;
        }
        if !out.iter().any(|seen| seen == dest) {
            out.push(dest.to_string());
        }
    }
    out
}

/// 图片文件头部记录的像素尺寸；只读头部，不解码像素。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn image_dimensions(source: &Path) -> Option<(u32, u32)> {
    let reader = ImageReader::open(source).ok()?.with_guessed_format().ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    (width > 0 && height > 0).then_some((width, height))
}

/// 图片文件头部记录的最大边；只读头部，不解码像素。
#[cfg(not(target_family = "wasm"))]
fn image_max_edge(source: &Path) -> Option<u32> {
    let (width, height) = image_dimensions(source)?;
    Some(width.max(height))
}

/// 补齐正文 Markdown 中缺失尺寸的图片宽高：
/// - 本地图片仅读文件头（零像素解码开销）；
/// - 远程图片占位图统一补 640×360。
/// 已在 `known` 中记录过的路径直接跳过，避免重复 I/O。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn probe_missing_image_dimensions(
    markdown: &str,
    dir: Option<&Path>,
    known: &std::collections::HashSet<String>,
) -> HashMap<String, (u32, u32)> {
    let mut out = HashMap::new();
    if let Some(dir) = dir {
        for dest in collect_local_image_targets(markdown) {
            if known.contains(&dest) || out.contains_key(&dest) {
                continue;
            }
            let Some(source) = safe_local_image_path(dir, &dest) else {
                continue;
            };
            if !source.is_file() {
                continue;
            }
            if let Some(dims) = image_dimensions(&source) {
                out.insert(dest, dims);
            }
        }
    }
    for dest in collect_remote_image_targets(markdown) {
        if !known.contains(&dest) && !out.contains_key(&dest) {
            out.insert(dest, REMOTE_PLACEHOLDER_SIZE);
        }
    }
    out
}

/// 网页演示没有本地磁盘文件，仅对远程占位图返回固定尺寸。
#[cfg(target_family = "wasm")]
pub(crate) fn probe_missing_image_dimensions(
    markdown: &str,
    _dir: Option<&Path>,
    known: &std::collections::HashSet<String>,
) -> HashMap<String, (u32, u32)> {
    let mut out = HashMap::new();
    for dest in collect_remote_image_targets(markdown) {
        if !known.contains(&dest) && !out.contains_key(&dest) {
            out.insert(dest, REMOTE_PLACEHOLDER_SIZE);
        }
    }
    out
}

/// 静态图是否需要生成 ≤1600px 的阅读副本。
#[cfg(not(target_family = "wasm"))]
fn oversized_static(source: &Path) -> bool {
    image_max_edge(source).is_some_and(|edge| edge > STATIC_DISPLAY_THRESHOLD)
}

/// 动图首帧缓存路径：源文件路径 + mtime + 长度共同做键，源图更新后自然换新。
#[cfg(not(target_family = "wasm"))]
fn frame_cache_path(cache_dir: &Path, source: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(source).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(web_time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.to_string_lossy().hash(&mut hasher);
    let key = hasher.finish();
    Some(cache_dir.join(format!(
        "{key:016x}-{modified}-{}.jpg",
        meta.len()
    )))
}

/// 唯一临时名 + 原子 rename 落盘，避免并发/重入互相覆盖；
/// 目标已存在（被另一任务写好）或本次写入失败时，都以「目标是否就绪」为准。
#[cfg(not(target_family = "wasm"))]
fn write_atomic(dest: &Path, bytes: &[u8]) -> bool {
    let unique = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = dest.with_file_name(format!(
        ".{}.{}.{}.tmp",
        dest.file_name().and_then(|n| n.to_str()).unwrap_or("frame"),
        std::process::id(),
        unique
    ));
    if std::fs::write(&tmp, bytes).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return dest.is_file();
    }
    if std::fs::rename(&tmp, dest).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return dest.is_file();
    }
    true
}

/// 把源图首帧缩放到最长边不超过 `max_edge`，叠到浅色底后编码为 JPEG 写入 `dest`。
/// 只解首帧（多帧格式也只读第一帧）；解码失败返回 `false`。
#[cfg(not(target_family = "wasm"))]
fn encode_scaled_jpeg(source: &Path, dest: &Path, max_edge: u32, quality: u8) -> bool {
    let Ok(reader) = ImageReader::open(source).and_then(|reader| reader.with_guessed_format()) else {
        return false;
    };
    let Ok(image) = reader.decode() else {
        return false;
    };
    let image = if image.width().max(image.height()) > max_edge {
        image.thumbnail(max_edge, max_edge)
    } else {
        image
    };
    // 动图/透明图常带透明区：先叠到浅色底，避免 JPEG 把透明压成纯黑。
    let rgba: RgbaImage = image.to_rgba8();
    let mut canvas = RgbaImage::from_pixel(
        rgba.width(),
        rgba.height(),
        Rgba([244, 244, 246, 255]),
    );
    image::imageops::overlay(&mut canvas, &rgba, 0, 0);
    let rgb = DynamicImage::ImageRgba8(canvas).to_rgb8();
    let mut bytes = Vec::new();
    if JpegEncoder::new_with_quality(&mut bytes, quality)
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            ExtendedColorType::Rgb8,
        )
        .is_err()
    {
        return false;
    }
    let Some(parent) = dest.parent() else {
        return false;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return false;
    }
    write_atomic(dest, &bytes)
}

/// 生成（或复用）阅读用静态图：动图取首帧、静态大图整图缩放，统一落成 ≤1600px JPEG。
/// 解码失败返回 `None`，调用方回退原图。
#[cfg(not(target_family = "wasm"))]
fn ensure_static_frame(source: &Path, cache_dir: &Path) -> Option<PathBuf> {
    let dest = frame_cache_path(cache_dir, source)?;
    if dest.is_file() {
        return Some(dest);
    }
    encode_scaled_jpeg(source, &dest, DISPLAY_MAX_EDGE, DISPLAY_JPEG_QUALITY).then_some(dest)
}

/// 社交图集迷你缩略图缓存路径：与阅读用副本共用源文件哈希/mtime/长度键，
/// 额外带 `-thumb128` 尺寸后缀，源图更新后自动换新。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn social_thumb_cache_path(cache_dir: &Path, source: &Path) -> Option<PathBuf> {
    let base = frame_cache_path(cache_dir, source)?;
    let stem = base.file_stem()?.to_str()?;
    Some(cache_dir.join(format!(
        "{stem}-thumb{}.jpg",
        SOCIAL_THUMB_MAX_EDGE
    )))
}

/// 生成或复用社交图集迷你缩略图（≤128px 静态首帧 JPEG），供 48×36 槽位解码，
/// 绝不把每个 slot 的完整原图解码进显存。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn ensure_social_thumb(source: &Path, cache_dir: &Path) -> Option<PathBuf> {
    let dest = social_thumb_cache_path(cache_dir, source)?;
    if dest.is_file() {
        return Some(dest);
    }
    encode_scaled_jpeg(
        source,
        &dest,
        SOCIAL_THUMB_MAX_EDGE,
        SOCIAL_THUMB_JPEG_QUALITY,
    )
    .then_some(dest)
}

/// 社交图集迷你缩略图规划结果。
pub(crate) enum SocialThumbPlan {
    Ready(HashMap<String, PathBuf>),
    Pending,
}

/// 规划社交图集迷你缩略图：已落盘缓存直接复用；任一本地槽位需要现解码则返回
/// `Pending` 交给后台线程生成，避免首帧在 UI 线程解码整张原图。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn plan_social_thumbs(
    dests: &[String],
    dir: &Path,
    cache_dir: &Path,
) -> SocialThumbPlan {
    let mut thumbs = HashMap::new();
    let mut pending = false;
    for dest in dests {
        let Some(source) = safe_local_image_path(dir, dest) else {
            continue;
        };
        if !source.is_file() {
            continue;
        }
        match social_thumb_cache_path(cache_dir, &source) {
            Some(cached) if cached.is_file() => {
                thumbs.insert(dest.clone(), cached);
            }
            Some(_) => pending = true,
            None => {}
        }
    }
    if pending {
        SocialThumbPlan::Pending
    } else {
        SocialThumbPlan::Ready(thumbs)
    }
}

/// 后台生成社交图集迷你缩略图（含已缓存项直接复用）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn hydrate_social_thumbs(
    dests: &[String],
    dir: &Path,
    cache_dir: &Path,
) -> HashMap<String, PathBuf> {
    let mut thumbs = HashMap::new();
    for dest in dests {
        let Some(source) = safe_local_image_path(dir, dest) else {
            continue;
        };
        if !source.is_file() {
            continue;
        }
        if let Some(thumb) = ensure_social_thumb(&source, cache_dir) {
            thumbs.insert(dest.clone(), thumb);
        }
    }
    thumbs
}

/// 网页演示不做本地磁盘缩略图预处理。
#[cfg(target_family = "wasm")]
pub(crate) fn plan_social_thumbs(
    _dests: &[String],
    _dir: &Path,
    _cache_dir: &Path,
) -> SocialThumbPlan {
    SocialThumbPlan::Ready(HashMap::new())
}

#[cfg(target_family = "wasm")]
pub(crate) fn hydrate_social_thumbs(
    _dests: &[String],
    _dir: &Path,
    _cache_dir: &Path,
) -> HashMap<String, PathBuf> {
    HashMap::new()
}

/// 一次载入的图片预处理计划。
pub(crate) enum HydratePlan {
    /// 没有需要解码缩放的图片（命中缓存或普通尺寸），映射可同步生成、首帧直接上屏。
    Ready(HashMap<String, PathBuf>),
    /// 存在需要解码的动图 / 超大静态图，必须放后台，完成前先别切正文。
    Pending,
}

/// 扫描正文里的本地图片，返回已命中缓存的映射，以及是否还有图片需要现解码。
///
/// 只做路径解析与文件头读取（尺寸），不解码像素；因此可以在 UI 线程同步调用。
/// 网页演示不做动图首帧预处理：正文图片本来就是静态资源。
#[cfg(target_family = "wasm")]
pub(crate) fn plan(_markdown: &str, _dir: &Path, _cache_dir: &Path) -> HydratePlan {
    HydratePlan::Ready(HashMap::new())
}

/// 网页演示没有需要后台生成的图片副本。
#[cfg(target_family = "wasm")]
pub(crate) fn hydrate(
    _markdown: &str,
    _dir: &Path,
    _cache_dir: &Path,
) -> HashMap<String, PathBuf> {
    HashMap::new()
}

/// 携带额外模板图片目标的规划入口；网页演示直接就绪。
#[cfg(target_family = "wasm")]
pub(crate) fn plan_with_extra_images(
    _markdown: &str,
    _extra_images: &[String],
    _dir: &Path,
    _cache_dir: &Path,
) -> HydratePlan {
    HydratePlan::Ready(HashMap::new())
}

/// 携带额外模板图片目标的预处理入口；网页演示无缓存副本。
#[cfg(target_family = "wasm")]
pub(crate) fn hydrate_with_extra_images(
    _markdown: &str,
    _extra_images: &[String],
    _dir: &Path,
    _cache_dir: &Path,
) -> HashMap<String, PathBuf> {
    HashMap::new()
}

/// 是否需要生成静态首帧副本：动图、APNG（含 `.png`）与头不完整的容器都预处理；
/// 静态 WebP/AVIF/PNG 不额外生成，走原图有界路径。
#[cfg(not(target_family = "wasm"))]
fn needs_static_frame(source: &Path, ext: &str) -> bool {
    if crate::media_sniff::ext_is_always_animated(ext) {
        return true;
    }
    if !crate::media_sniff::ext_needs_sniff(ext) {
        return false;
    }
    !matches!(
        crate::animated_images::cached_animated_probe(source).map(|probe| probe.state),
        Some(crate::media_sniff::AnimationState::Static)
    )
}

#[cfg(not(target_family = "wasm"))]
fn scan_local_overrides(
    markdown: &str,
    extra_images: &[String],
    dir: &Path,
    cache_dir: &Path,
) -> (HashMap<String, PathBuf>, bool) {
    let mut out = HashMap::new();
    let mut pending = false;
    for dest in collect_local_image_targets_with_extra(markdown, extra_images) {
        let Some(source) = safe_local_image_path(dir, &dest) else {
            continue;
        };
        if !source.is_file() {
            continue;
        }
        crate::animated_images::invalidate_animated_probe(&source);
        let ext = source
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let animated = needs_static_frame(&source, ext);
        if !animated && !oversized_static(&source) {
            continue;
        }
        match frame_cache_path(cache_dir, &source) {
            Some(cached) if cached.is_file() => {
                out.insert(dest, cached);
            }
            Some(_) => pending = true,
            None => {}
        }
    }
    (out, pending)
}

/// 规划一次正文载入：能同步就绪就返回完整映射，需要解码则交给后台。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn plan(markdown: &str, dir: &Path, cache_dir: &Path) -> HydratePlan {
    plan_with_extra_images(markdown, &[], dir, cache_dir)
}

/// 规划正文 + 模板图片的预处理：模板里的动图/超大静态图同样进等待门与缓存映射。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn plan_with_extra_images(
    markdown: &str,
    extra_images: &[String],
    dir: &Path,
    cache_dir: &Path,
) -> HydratePlan {
    let (mut overrides, pending) = scan_local_overrides(markdown, extra_images, dir, cache_dir);
    if pending {
        return HydratePlan::Pending;
    }
    add_remote_placeholders(markdown, extra_images, cache_dir, &mut overrides);
    HydratePlan::Ready(overrides)
}

/// 扫描期间是否确实有图片需要现解码（动图首帧 / 超 2048px 且未命中缓存的静态图）。
#[cfg(test)]
#[cfg(not(target_family = "wasm"))]
fn needs_preprocess(markdown: &str, dir: &Path, cache_dir: &Path) -> bool {
    scan_local_overrides(markdown, &[], dir, cache_dir).1
}

/// 远程图片在当前应用里没有网络加载器：为正文里每个远程地址准备同一张可见占位图。
#[cfg(not(target_family = "wasm"))]
fn add_remote_placeholders(
    markdown: &str,
    extra_images: &[String],
    cache_dir: &Path,
    overrides: &mut HashMap<String, PathBuf>,
) {
    let remote = collect_remote_image_targets_with_extra(markdown, extra_images);
    if remote.is_empty() {
        return;
    }
    let Some(placeholder) = ensure_remote_placeholder(cache_dir) else {
        return;
    };
    for dest in remote {
        overrides.insert(dest, placeholder.clone());
    }
}

/// 生成（或复用）远程图片占位图：640×360 浅灰卡片 + 细边框，替代纯空白。
#[cfg(not(target_family = "wasm"))]
fn ensure_remote_placeholder(cache_dir: &Path) -> Option<PathBuf> {
    let dest = cache_dir.join(REMOTE_PLACEHOLDER);
    if dest.is_file() {
        return Some(dest);
    }
    let (width, height) = (640u32, 360u32);
    let mut canvas = RgbaImage::from_pixel(width, height, Rgba([237, 239, 243, 255]));
    let border = Rgba([206, 211, 219, 255]);
    for x in 0..width {
        canvas.put_pixel(x, 0, border);
        canvas.put_pixel(x, height - 1, border);
    }
    for y in 0..height {
        canvas.put_pixel(0, y, border);
        canvas.put_pixel(width - 1, y, border);
    }
    // 中间画一个简洁的「山峰 + 太阳」图形，注明这是图片占位而非加载失败。
    let glyph = Rgba([176, 183, 194, 255]);
    fn draw_mountain(canvas: &mut RgbaImage, left: u32, right: u32, peak_y: u32, color: Rgba<u8>) {
        let mid = (left + right) / 2;
        let half = ((right - left) / 2).max(1);
        for x in left..=right {
            let rise = half.saturating_sub(mid.abs_diff(x)) * (250 - peak_y) / half;
            for y in (250 - rise)..250 {
                canvas.put_pixel(x, y, color);
            }
        }
    }
    draw_mountain(&mut canvas, 180, 340, 205, glyph);
    draw_mountain(&mut canvas, 300, 470, 228, glyph);
    for y in 115..155u32 {
        for x in 390..430u32 {
            let dx = x as i32 - 410;
            let dy = y as i32 - 135;
            if dx * dx + dy * dy <= 20 * 20 {
                canvas.put_pixel(x, y, glyph);
            }
        }
    }
    let rgb = DynamicImage::ImageRgba8(canvas).to_rgb8();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 86)
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            ExtendedColorType::Rgb8,
        )
        .ok()?;
    std::fs::create_dir_all(cache_dir).ok()?;
    write_atomic(&dest, &bytes).then_some(dest)
}

/// 为文章正文生成「图片 URI -> 阅读用缓存图」映射：
/// 动图取静态首帧、超 2048px 的静态大图缩放为 ≤1600px 副本、远程图给占位图。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn hydrate(
    markdown: &str,
    dir: &Path,
    cache_dir: &Path,
) -> HashMap<String, PathBuf> {
    hydrate_with_extra_images(markdown, &[], dir, cache_dir)
}

/// 生成正文 + 模板图片的阅读用图片映射（动图首帧、静态大图副本、远程占位图）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn hydrate_with_extra_images(
    markdown: &str,
    extra_images: &[String],
    dir: &Path,
    cache_dir: &Path,
) -> HashMap<String, PathBuf> {
    let mut out = HashMap::new();
    for dest in collect_local_image_targets_with_extra(markdown, extra_images) {
        let Some(source) = safe_local_image_path(dir, &dest) else {
            continue;
        };
        if !source.is_file() {
            continue;
        }
        crate::animated_images::invalidate_animated_probe(&source);
        let ext = source
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let animated = needs_static_frame(&source, ext);
        if !animated && !oversized_static(&source) {
            continue;
        }
        if let Some(frame) = ensure_static_frame(&source, cache_dir) {
            out.insert(dest, frame);
        }
    }
    add_remote_placeholders(markdown, extra_images, cache_dir, &mut out);
    out
}

#[cfg(test)]
#[path = "../tests/unit/reader_frames_tests.rs"]
mod tests;
