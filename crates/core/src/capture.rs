//! 捕获图片下载：阻塞 HTTP、15s 超时、最多 3 次重定向、单图 20MB。

use std::io::Read;
use std::path::Path;

use image::ImageFormat;
use sha2::{Digest, Sha256};
use url::Url;

use crate::api::CaptureImage;
use crate::meta;
use crate::palette;
use crate::util::hex_lower;

pub(crate) const BROWSER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// 单张图片上限。
pub(crate) const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
/// 页面批量存图数量上限（既有契约，不能随文章快照放宽）。
pub(crate) const MAX_PAGE_IMAGES: usize = 50;
/// 文章/整页快照图片数量上限。
pub(crate) const MAX_ARTICLE_IMAGES: usize = 500;
/// 文章 Markdown 上限。
pub(crate) const MAX_MARKDOWN_BYTES: usize = 1024 * 1024;
/// 文章 HTML 上限。
pub(crate) const MAX_HTML_BYTES: usize = 16 * 1024 * 1024;
/// 站点图标上限：扩展已压成 64×64 PNG，这里只防御异常载荷。
pub(crate) const MAX_SITE_ICON_BYTES: usize = 256 * 1024;
/// 作者头像上限：扩展已压成 192×192 主头像 / 96×96 引用头像 PNG，这里只防御异常载荷。
pub(crate) const MAX_AUTHOR_AVATAR_BYTES: usize = 256 * 1024;
pub(crate) const MAX_QUOTE_AVATARS: usize = 30;
/// 单张内联 data 图片上限（解码后字节）：扩展栅格化的内联 SVG 走这条通道。
pub(crate) const MAX_INLINE_DATA_IMAGE_BYTES: usize = 2 * 1024 * 1024;
/// 单页内联 data 图片数量上限。
pub(crate) const MAX_INLINE_DATA_IMAGES: usize = 20;
/// 仅快照样式背景图使用的角色：仍尝试下载以保快照外观，失败不算「正文未本地化」。
pub(crate) const SNAPSHOT_IMAGE_ROLE: &str = "snapshot";
/// 仅作视频封面的角色（借道浏览器取字节）：失败只影响视频卡片，不算正文缺图。
pub(crate) const POSTER_IMAGE_ROLE: &str = "poster";

/// 实况伴生短视频下载/解码结果（字节 + 规范扩展名）。
#[derive(Clone, Debug)]
pub(crate) struct LiveVideoBytes {
    pub bytes: Vec<u8>,
    pub ext: String,
}

fn live_video_ext_from_url(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let ext = Path::new(parsed.path())
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)?;
    crate::quiet_gallery::is_video_ext(&ext).then_some(ext)
}

fn live_video_mime_ext(meta: &str) -> Option<String> {
    let lower = meta.to_ascii_lowercase();
    if lower.contains("quicktime") {
        Some("mov".to_string())
    } else if lower.contains("webm") {
        Some("webm".to_string())
    } else if lower.contains("mp4") || lower.contains("m4v") {
        Some("mp4".to_string())
    } else {
        None
    }
}

/// 下载响应头 Content-Type 白名单：视频/通用二进制可过，HTML/JSON/图片等错误响应直接拒绝。
fn live_video_content_type_allowed(header: &str) -> bool {
    let mime = header
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if mime.is_empty() {
        return true;
    }
    mime.starts_with("video/")
        || matches!(
            mime.as_str(),
            "application/octet-stream"
                | "binary/octet-stream"
                | "application/mp4"
                | "application/quicktime"
        )
}

/// HTML / XML / JSON 错误页的文本前缀（忽略 BOM 与前导空白）。
fn looks_like_text_error_page(bytes: &[u8]) -> bool {
    let mut head = &bytes[..bytes.len().min(128)];
    if head.starts_with(&[0xEF, 0xBB, 0xBF]) {
        head = &head[3..];
    }
    while head.first().is_some_and(|byte| byte.is_ascii_whitespace()) {
        head = &head[1..];
    }
    let snippet = String::from_utf8_lossy(&head[..head.len().min(64)]).to_ascii_lowercase();
    snippet.starts_with("<!doctype")
        || snippet.starts_with("<html")
        || snippet.starts_with("<head")
        || snippet.starts_with("<script")
        || snippet.starts_with("<?xml")
        || snippet.starts_with('{')
        || snippet.starts_with('[')
}

/// 校验视频容器魔数（严格拒绝把 ftyp HEIC/AVIF 静态图当视频，也拒绝纯文本 200 响应）。
fn sniff_live_video_container(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        let image_brand = [
            b"heic", b"heix", b"hevc", b"hevx", b"mif1", b"msf1", b"avif", b"avis", b"heim",
            b"heis", b"hevm", b"hevs",
        ]
        .iter()
        .any(|candidate| candidate.as_slice() == brand);
        if image_brand {
            return None;
        }
        return Some(if brand == b"qt  " { "mov" } else { "mp4" });
    }
    if bytes.len() >= 8
        && matches!(&bytes[4..8], b"moov" | b"mdat" | b"wide" | b"free")
    {
        return Some("mov");
    }
    if bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return Some("webm");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"AVI " {
        return Some("avi");
    }
    None
}

/// 直链下载实况视频的统一响应校验：大小 / Content-Type / 文本错误页 / 容器魔数。
fn validate_live_video_download(
    bytes: &[u8],
    content_type: Option<&str>,
    url: &str,
) -> Option<String> {
    if bytes.is_empty() || bytes.len() as u64 > crate::api::MAX_LIVE_VIDEO_BYTES {
        return None;
    }
    if let Some(content_type) = content_type.filter(|value| !value.trim().is_empty()) {
        if !live_video_content_type_allowed(content_type) {
            return None;
        }
    }
    if looks_like_text_error_page(bytes) {
        return None;
    }
    let sniffed = sniff_live_video_container(bytes)?;
    let ext = live_video_ext_from_url(url)
        .or_else(|| content_type.and_then(live_video_mime_ext))
        .unwrap_or_else(|| sniffed.to_string());
    crate::quiet_gallery::is_video_ext(&ext).then_some(ext)
}

/// 解析捕获图片携带的实况伴生短视频的结果。
/// 区分“未请求实况”“伴生件就绪”“已请求但失败”，失败原因用于部分成功上报而不是静默吞掉。
#[derive(Clone, Debug)]
pub(crate) enum LiveVideoResolution {
    NotRequested,
    Ready(LiveVideoBytes),
    Failed(String),
}

/// 解析捕获图片携带的实况伴生短视频：优先浏览器内联字节，其次直链下载。
/// 主图仍可保存为静态图，但伴生件失败必须以 `Failed` 明确上报，供界面提示与后续重试补齐。
pub(crate) fn resolve_live_video(
    image: &CaptureImage,
    referer: Option<&str>,
) -> LiveVideoResolution {
    if let Some(raw) = image
        .live_video_data_base64
        .as_deref()
        .map(str::trim)
        .filter(|raw| !raw.is_empty())
    {
        let (bytes, meta) = match decode_inline_parts(raw) {
            Ok(value) => value,
            Err(_) => return LiveVideoResolution::Failed("内联实况视频数据无法解码".to_string()),
        };
        if bytes.is_empty() || bytes.len() as u64 > crate::api::MAX_LIVE_VIDEO_BYTES {
            return LiveVideoResolution::Failed(
                "内联实况视频为空或超过体积上限".to_string(),
            );
        }
        let mut ext = live_video_mime_ext(&meta)
            .or_else(|| image.live_video_url.as_deref().and_then(live_video_ext_from_url))
            .unwrap_or_else(|| "mov".to_string());
        if !crate::quiet_gallery::is_video_ext(&ext) {
            ext = "mov".to_string();
        }
        return LiveVideoResolution::Ready(LiveVideoBytes { bytes, ext });
    }
    let Some(url) = image
        .live_video_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
    else {
        return LiveVideoResolution::NotRequested;
    };
    let parsed = match Url::parse(url) {
        Ok(parsed) if matches!(parsed.scheme(), "http" | "https") => parsed,
        _ => return LiveVideoResolution::Failed("实况视频直链无效".to_string()),
    };
    let _ = parsed;
    let agent = crate::net::agent();
    let mut req = agent
        .get(url)
        .set("User-Agent", BROWSER_UA)
        .set("Accept", "video/mp4,video/quicktime,video/*,*/*;q=0.8");
    if let Some(referer) = referer.map(str::trim).filter(|r| !r.is_empty()) {
        if let Ok(ref_url) = Url::parse(referer) {
            if matches!(ref_url.scheme(), "http" | "https") {
                req = req.set("Referer", referer);
            }
        }
    }
    let response = match req.call() {
        Ok(response) => response,
        Err(_) => return LiveVideoResolution::Failed("实况视频下载请求失败".to_string()),
    };
    let status = response.status();
    if !(200..300).contains(&status) {
        return LiveVideoResolution::Failed(format!("实况视频下载返回 HTTP {status}"));
    }
    let content_type = response.header("content-type").map(str::to_string);
    if response
        .header("content-length")
        .and_then(|value| value.trim().parse::<u64>().ok())
        .is_some_and(|length| length > crate::api::MAX_LIVE_VIDEO_BYTES)
    {
        return LiveVideoResolution::Failed("实况视频超过体积上限".to_string());
    }
    let mut bytes = Vec::new();
    if response
        .into_reader()
        .take(crate::api::MAX_LIVE_VIDEO_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return LiveVideoResolution::Failed("实况视频下载中断".to_string());
    }
    if bytes.len() as u64 > crate::api::MAX_LIVE_VIDEO_BYTES {
        return LiveVideoResolution::Failed("实况视频超过体积上限".to_string());
    }
    let Some(ext) = validate_live_video_download(&bytes, content_type.as_deref(), url) else {
        return LiveVideoResolution::Failed("实况视频响应不是有效视频".to_string());
    };
    LiveVideoResolution::Ready(LiveVideoBytes { bytes, ext })
}

/// 从失败列表里剔除「只在快照背景图 / 视频封面角色中出现」的 URL。
///
/// 快照会为外观收集样式表 `background-image`（loading 动画、图标、背景纹理），
/// 站点自身都可能缺失这些资源；视频封面则只是卡片用图。它们不在正文里，
/// 失败不该触发阅读器「有 N 张外链图片未能本地化（正文以占位图显示）」的提示。
/// 同一 URL 只要还以其他角色（cover / inline）出现过，就仍按内容图失败上报。
pub(crate) fn drop_snapshot_only_failures(
    images: &[CaptureImage],
    failed: &mut Vec<(String, String)>,
) {
    use std::collections::HashSet;
    let mut content: HashSet<&str> = HashSet::new();
    let mut auxiliary: HashSet<&str> = HashSet::new();
    for image in images {
        let url = image.url.trim();
        if url.is_empty() {
            continue;
        }
        if image.role.eq_ignore_ascii_case(SNAPSHOT_IMAGE_ROLE)
            || image.role.eq_ignore_ascii_case(POSTER_IMAGE_ROLE)
        {
            auxiliary.insert(url);
        } else {
            content.insert(url);
        }
    }
    if auxiliary.is_empty() {
        return;
    }
    failed.retain(|(url, _)| {
        let url = url.trim();
        !auxiliary.contains(url) || content.contains(url)
    });
}

/// 把捕获失败清单折算成条目里的 `failed_images`：保持首次出现顺序、按 URL 去重，
/// 并排除只属于内联 data URL 的跳过项（不计入外链图片未本地化提示）。
pub(crate) fn unique_failed_image_urls(failed: &[(String, String)]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (url, _) in failed {
        if url.starts_with("data:") {
            continue;
        }
        let key = url.trim();
        if key.is_empty() || !seen.insert(key.to_string()) {
            continue;
        }
        out.push(url.clone());
    }
    out
}

/// 下载或解码后的图片。
#[derive(Clone)]
pub(crate) struct DownloadedImage {
    pub bytes: Vec<u8>,
    pub ext: &'static str,
    pub sha256: String,
    pub width: u32,
    pub height: u32,
    pub palette: Vec<String>,
    /// 派生预览 PNG（SVG/TIFF/BMP/ICO 由核心生成；AVIF/HEIC/HEIF 来自扩展单独转码的预览）：
    /// 字节与展示尺寸，原文件仍按 `bytes` 保留且原样落盘。
    pub render: Option<RenderedPng>,
    /// 解码后 alpha 通道全为 0：没有可见内容的透明占位图，落库时按无效图处理。
    pub fully_transparent: bool,
}

/// 派生 PNG 及其展示尺寸。
#[derive(Clone)]
pub(crate) struct RenderedPng {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// 优先使用扩展直接上传的图片字节，缺失时回退为桌面端带 Referer 下载。
pub(crate) fn resolve_image(
    image: &CaptureImage,
    referer: Option<&str>,
) -> std::result::Result<DownloadedImage, String> {
    if let Some(raw) = image.data_base64.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        match decode_inline_with_preview(raw, image.preview_data_base64.as_deref()) {
            Ok(decoded) => return Ok(decoded),
            Err(err) => {
                // 现代格式缺少/带有无效预览时不能悄悄回退去桌面端直连下载：桌面端同样无法
                // 解码该原图，直接返回明确原因让扩展如实提示。
                if image.url.trim().is_empty() || err.starts_with("modern_preview") {
                    return Err(err);
                }
            }
        }
    }
    // 扩展把内联 <svg> 栅格化成 data URL 后作为图片地址传回；直接就地解码。
    if image.url.trim().starts_with("data:") {
        return decode_inline_with_preview(image.url.trim(), image.preview_data_base64.as_deref());
    }
    let referer = effective_referer(&image.url, referer);
    download_image(&image.url, referer.as_deref())
}

/// 防盗链图床的 Referer 兜底：来源页是 b23.tv / t.bilibili.com / 空值时，
/// 仍给图床一个可用的主站 Referer，避免回退下载 403。
pub(crate) fn effective_referer(image_url: &str, page_referer: Option<&str>) -> Option<String> {
    if let Some(referer) = Url::parse(image_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .and_then(|host| crate::sites::anti_hotlink_referer_for_host(&host))
    {
        return Some(referer.to_string());
    }
    page_referer
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .filter(|value| {
            Url::parse(value)
                .map(|url| matches!(url.scheme(), "http" | "https"))
                .unwrap_or(false)
        })
        .map(ToOwned::to_owned)
}

/// 拆分内联 Base64（支持裸 Base64 或 `data:image/...;base64,...`），返回字节与 MIME 元信息。
fn decode_inline_parts(raw: &str) -> std::result::Result<(Vec<u8>, String), String> {
    let (meta, payload) = if let Some(rest) = raw.strip_prefix("data:") {
        let Some((meta, data)) = rest.split_once(";base64,") else {
            return Err("bad_data_url".to_string());
        };
        (meta.to_ascii_lowercase(), data)
    } else {
        (String::new(), raw)
    };
    let bytes = decode_base64(payload).ok_or_else(|| "bad_base64".to_string())?;
    Ok((bytes, meta))
}

/// 解码扩展传来的 Base64（支持裸 Base64 或 `data:image/...;base64,...`）。
pub(crate) fn decode_inline_base64(raw: &str) -> std::result::Result<DownloadedImage, String> {
    let (bytes, _meta) = decode_inline_parts(raw)?;
    if sniff_modern_ext(&bytes).is_some() {
        return Err("modern_preview_required".to_string());
    }
    decode_image_bytes(bytes)
}

/// 解码扩展传来的图片字节；AVIF/HEIC/HEIF 原图必须同时带独立预览，否则明确失败。
fn decode_inline_with_preview(
    raw: &str,
    preview_raw: Option<&str>,
) -> std::result::Result<DownloadedImage, String> {
    let (bytes, _meta) = decode_inline_parts(raw)?;
    if let Some(ext) = sniff_modern_ext(&bytes) {
        return decode_modern_original(bytes, ext, preview_raw);
    }
    decode_image_bytes(bytes)
}

/// 下载图片；失败返回简短原因，供 `CaptureReport.failed` 使用。
pub(crate) fn download_image(
    url: &str,
    referer: Option<&str>,
) -> std::result::Result<DownloadedImage, String> {
    let parsed = Url::parse(url).map_err(|_| "bad_url".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("unsupported_scheme".to_string());
    }

    let agent = crate::net::agent();
    let mut req = agent
        .get(url)
        .set("User-Agent", BROWSER_UA)
        .set(
            "Accept",
            "image/webp,image/apng,image/png,image/jpeg,image/*,*/*;q=0.8",
        );
    if let Some(referer) = referer.map(str::trim).filter(|r| !r.is_empty()) {
        if let Ok(ref_url) = Url::parse(referer) {
            if matches!(ref_url.scheme(), "http" | "https") {
                req = req.set("Referer", referer);
            }
        }
    }
    let response = req.call().map_err(|error| match error {
        ureq::Error::Status(code, _) => format!("http_{code}"),
        ureq::Error::Transport(_) => "network_error".to_string(),
    })?;

    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_IMAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "read_error".to_string())?;
    decode_image_bytes(bytes)
}

/// 识别 AVIF/HEIC/HEIF（ISO BMFF `ftyp` 品牌），返回落盘扩展名。
/// 核心不直接解码这些格式，由扩展单独生成预览后原样保留这份原始字节。
/// 只有通用容器品牌（mif1/heif/hif1）时保守按 `heif` 处理，不借 MIME 猜具体编码。
fn sniff_modern_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return None;
    }
    let size = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let end = bytes.len().min(if (8..1024).contains(&size) { size } else { 64 });
    let brands = &bytes[8..end];
    let has = |tag: &[u8]| brands.windows(tag.len()).any(|window| window == tag);
    if has(b"avif") || has(b"avis") {
        return Some("avif");
    }
    if has(b"heic")
        || has(b"heix")
        || has(b"hevc")
        || has(b"hevx")
        || has(b"heim")
        || has(b"heis")
    {
        return Some("heic");
    }
    if has(b"heif") || has(b"hif1") || has(b"mif1") {
        return Some("heif");
    }
    None
}

/// 解码扩展提供的独立预览（WebP/PNG/JPEG 等常见位图），统一编码为 PNG 派生图。
fn decode_preview_png(
    raw: &str,
) -> std::result::Result<(RenderedPng, Vec<String>, bool), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("modern_preview_required".to_string());
    }
    let (bytes, _meta) = decode_inline_parts(trimmed)
        .map_err(|_| "modern_preview_invalid".to_string())?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err("modern_preview_invalid".to_string());
    }
    let format = image::guess_format(&bytes).map_err(|_| "modern_preview_invalid".to_string())?;
    if !matches!(
        format,
        ImageFormat::Jpeg
            | ImageFormat::Png
            | ImageFormat::Gif
            | ImageFormat::WebP
            | ImageFormat::Bmp
            | ImageFormat::Tiff
            | ImageFormat::Ico
    ) {
        return Err("modern_preview_invalid".to_string());
    }
    let decoded = image::load_from_memory_with_format(&bytes, format)
        .map_err(|_| "modern_preview_invalid".to_string())?;
    let orientation = meta::orientation_bytes(&bytes);
    let image = meta::apply_orientation(decoded, orientation);
    if image.width() == 0 || image.height() == 0 {
        return Err("modern_preview_invalid".to_string());
    }
    let palette = palette::extract(&image);
    let fully_transparent = is_fully_transparent(&image);
    let rendered = crate::render::render_image(&image)
        .map_err(|_| "modern_preview_invalid".to_string())?;
    Ok((
        RenderedPng {
            png: rendered.png,
            width: rendered.width,
            height: rendered.height,
        },
        palette,
        fully_transparent,
    ))
}

/// 现代格式原图：`bytes` 原样保留（sha256/字节数/扩展名都以原图为准），预览单独落成派生 PNG。
fn decode_modern_original(
    bytes: Vec<u8>,
    ext: &'static str,
    preview_raw: Option<&str>,
) -> std::result::Result<DownloadedImage, String> {
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err("too_large".to_string());
    }
    if bytes.is_empty() {
        return Err("empty_body".to_string());
    }
    let preview_raw = preview_raw
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "modern_preview_required".to_string())?;
    let (render, palette, fully_transparent) = decode_preview_png(preview_raw)?;
    let sha256 = hex_lower(&Sha256::digest(&bytes));
    let width = render.width;
    let height = render.height;
    Ok(DownloadedImage {
        bytes,
        ext,
        sha256,
        width,
        height,
        palette,
        render: Some(render),
        fully_transparent,
    })
}

pub(crate) fn decode_image_bytes(bytes: Vec<u8>) -> std::result::Result<DownloadedImage, String> {
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err("too_large".to_string());
    }
    if bytes.is_empty() {
        return Err("empty_body".to_string());
    }
    if sniff_modern_ext(&bytes).is_some() {
        return Err("modern_preview_required".to_string());
    }

    let sha256 = hex_lower(&Sha256::digest(&bytes));
    let format = match image::guess_format(&bytes) {
        Ok(format) => Some(format),
        // SVG 没有魔数：扩展已确认类型时按文档头再嗅一次。
        Err(_) if crate::render::looks_like_svg(&bytes) => None,
        Err(_) => return Err("unsupported_image".to_string()),
    };
    let Some(format) = format else {
        let raster = crate::render::rasterize_svg(&bytes).map_err(|_| "svg_render_failed".to_string())?;
        return Ok(DownloadedImage {
            bytes,
            ext: "svg",
            sha256,
            width: raster.width,
            height: raster.height,
            palette: raster.palette,
            render: Some(RenderedPng {
                png: raster.png,
                width: raster.width,
                height: raster.height,
            }),
            fully_transparent: false,
        });
    };
    let ext = image_ext(format).ok_or_else(|| "unsupported_image".to_string())?;
    let decoded = image::load_from_memory_with_format(&bytes, format)
        .map_err(|_| "unsupported_image".to_string())?;
    let orientation = meta::orientation_bytes(&bytes);
    let image = meta::apply_orientation(decoded, orientation);
    let width = image.width();
    let height = image.height();
    let fully_transparent = is_fully_transparent(&image);
    let palette = palette::extract(&image);
    let render = if crate::render::needs_render(ext) {
        let png = crate::render::render_image(&image).map_err(|_| "render_failed".to_string())?;
        Some(RenderedPng {
            png: png.png,
            width: png.width,
            height: png.height,
        })
    } else {
        None
    };
    drop(image);

    Ok(DownloadedImage {
        bytes,
        ext,
        sha256,
        width,
        height,
        palette,
        render,
        fully_transparent,
    })
}

/// 解码后是否 alpha 通道全为 0（完全透明的占位图）。
///
/// 判断刻意收窄：只有「全部像素都完全透明」才成立，半透明、白色、单色图
/// （真实内容里常见的白底 logo）都算有效图。没有 alpha 通道的格式（JPEG / RGB）
/// 天然不可能全透明，直接跳过额外转换。
fn is_fully_transparent(image: &image::DynamicImage) -> bool {
    if !image.color().has_alpha() {
        return false;
    }
    let all_clear = |buf: &image::RgbaImage| buf.pixels().all(|pixel| pixel.0[3] == 0);
    if let Some(buf) = image.as_rgba8() {
        return all_clear(buf);
    }
    // 灰度+alpha、16 位 alpha 等少见色彩类型统一转 RGBA8 再判定。
    all_clear(&image.to_rgba8())
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = [0u8; 4];
    let mut n = 0usize;
    let mut pad = 0usize;

    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            buf[n] = 0;
            n += 1;
            pad += 1;
        } else {
            if pad > 0 {
                return None;
            }
            let val = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                _ => return None,
            };
            buf[n] = val;
            n += 1;
        }
        if n == 4 {
            out.push((buf[0] << 2) | (buf[1] >> 4));
            if pad < 2 {
                out.push((buf[1] << 4) | (buf[2] >> 2));
            }
            if pad == 0 {
                out.push((buf[2] << 6) | buf[3]);
            }
            if out.len() as u64 > MAX_IMAGE_BYTES + 1 {
                return Some(out);
            }
            n = 0;
            pad = 0;
        }
    }
    if n == 1 {
        return None;
    }
    if n == 2 {
        out.push((buf[0] << 2) | (buf[1] >> 4));
    } else if n == 3 {
        out.push((buf[0] << 2) | (buf[1] >> 4));
        out.push((buf[1] << 4) | (buf[2] >> 2));
    }
    Some(out)
}

fn image_ext(format: ImageFormat) -> Option<&'static str> {
    match format {
        ImageFormat::Jpeg => Some("jpg"),
        ImageFormat::Png => Some("png"),
        ImageFormat::Gif => Some("gif"),
        ImageFormat::WebP => Some("webp"),
        ImageFormat::Bmp => Some("bmp"),
        ImageFormat::Tiff => Some("tiff"),
        ImageFormat::Ico => Some("ico"),
        _ => None,
    }
}

/// 解码扩展上传的 PNG 小图（data URL 或裸 Base64）；任何异常都返回 `None`。
/// 只接受能正常解码的 PNG，避免把任意字节写进受控小图文件。
fn decode_png_icon(raw: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let payload = raw.trim();
    let data = if let Some(rest) = payload.strip_prefix("data:") {
        let (meta, data) = rest.split_once(";base64,")?;
        if !meta.to_ascii_lowercase().starts_with("image/png") {
            return None;
        }
        data
    } else {
        payload
    };
    let bytes = decode_base64(data)?;
    if bytes.is_empty() || bytes.len() > max_bytes {
        return None;
    }
    let format = image::guess_format(&bytes).ok()?;
    if format != ImageFormat::Png {
        return None;
    }
    image::load_from_memory_with_format(&bytes, format).ok()?;
    Some(bytes)
}

/// 解码扩展上传的站点图标（64×64 PNG data URL 或裸 Base64）；异常返回 `None`。
pub(crate) fn decode_site_icon(raw: &str) -> Option<Vec<u8>> {
    decode_png_icon(raw, MAX_SITE_ICON_BYTES)
}

/// 解码扩展上传的作者头像（192×192 主头像 / 96×96 引用头像 PNG）；异常返回 `None`。
pub(crate) fn decode_author_avatar(raw: &str) -> Option<Vec<u8>> {
    decode_png_icon(raw, MAX_AUTHOR_AVATAR_BYTES)
}

const QUOTE_AVATAR_MARKER_PREFIX: &str = " <!--fullfold-quote-avatar:";

fn split_quote_avatar_marker(line: &str) -> Option<(&str, usize)> {
    let (header, marker) = line.rsplit_once(QUOTE_AVATAR_MARKER_PREFIX)?;
    if !header.starts_with("> **") {
        return None;
    }
    let index: usize = marker
        .strip_prefix("files/quote-avatar-")?
        .strip_suffix(".png-->")?
        .parse()
        .ok()?;
    Some((header, index))
}

fn quote_avatar_lines(markdown: &str) -> impl Iterator<Item = (&str, Option<(&str, usize)>)> {
    let mut fence = None;
    markdown.split_inclusive('\n').map(move |line| {
        let body = line.trim_end_matches(['\r', '\n']);
        if let Some((ch, len)) = fence {
            if crate::article::is_closing_fence(body, ch, len) {
                fence = None;
            }
            return (line, None);
        }
        fence = crate::article::opening_fence(body);
        (line, split_quote_avatar_marker(body))
    })
}

pub(crate) fn quote_avatar_paths(markdown: &str) -> impl Iterator<Item = String> + '_ {
    quote_avatar_lines(markdown).filter_map(|(_, marker)| {
        let (_, index) = marker?;
        (1..=MAX_QUOTE_AVATARS).contains(&index).then(|| quote_avatar_path(index))
    })
}

fn quote_avatar_path(index: usize) -> String {
    format!("files/quote-avatar-{index}.png")
}

/// Resolve only the quote header markers. These avatars stay outside the media list.
pub(crate) fn localize_quote_avatars(
    dir: &Path,
    markdown: &str,
    avatars: &[Option<String>],
) -> String {
    if !markdown.contains(QUOTE_AVATAR_MARKER_PREFIX) {
        return markdown.to_owned();
    }
    let mut localized = std::collections::HashMap::new();
    let mut same_content = std::collections::HashMap::<_, String>::new();
    let mut out = String::with_capacity(markdown.len());
    for (line, marker) in quote_avatar_lines(markdown) {
        if let Some((header, index)) = marker {
            let relative = localized.entry(index).or_insert_with(|| {
                if !(1..=MAX_QUOTE_AVATARS).contains(&index) {
                    return None;
                }
                let raw = avatars.get(index - 1)?.as_deref()?;
                let bytes = decode_author_avatar(raw)?;
                let sha = Sha256::digest(&bytes);
                if let Some(existing) = same_content.get(&sha) {
                    return Some(existing.clone());
                }
                let relative = quote_avatar_path(index);
                crate::util::atomic_write(&dir.join(&relative), &bytes).ok()?;
                same_content.insert(sha, relative.clone());
                Some(relative)
            });
            out.push_str(header);
            if let Some(relative) = relative {
                out.push_str(QUOTE_AVATAR_MARKER_PREFIX);
                out.push_str(relative);
                out.push_str("-->");
            }
            out.push_str(&line[line.trim_end_matches(['\r', '\n']).len()..]);
        } else {
            out.push_str(line);
        }
    }
    out
}

#[cfg(test)]
mod snapshot_role_tests {
    use super::{
        drop_snapshot_only_failures, unique_failed_image_urls, CaptureImage, POSTER_IMAGE_ROLE,
        SNAPSHOT_IMAGE_ROLE,
    };

    fn image(url: &str, role: &str) -> CaptureImage {
        CaptureImage {
            url: url.to_string(),
            role: role.to_string(),
            live_video_url: None,
            live_video_data_base64: None,
            ..Default::default()
        }
    }

    fn failed(url: &str) -> (String, String) {
        (url.to_string(), "http_404".to_string())
    }

    #[test]
    fn snapshot_only_failures_do_not_reach_the_body_hint() {
        // 真实样本：zhanghaowg.com 的 layui 主题在样式表里引用缺失的
        // loading/icon 背景图，站点自身 404；它们进入快照下载清单后
        // 曾导致阅读器误报「有 6 张外链图片未能本地化」。
        let images = vec![
            image("https://zhanghaowg.com/assets/common/css/loading-1.gif", SNAPSHOT_IMAGE_ROLE),
            image("https://zhanghaowg.com/assets/common/css/icon.png", SNAPSHOT_IMAGE_ROLE),
            image("https://zhanghaowg.com/photo.png", "inline"),
        ];
        let mut failures = vec![
            failed("https://zhanghaowg.com/assets/common/css/loading-1.gif"),
            failed("https://zhanghaowg.com/assets/common/css/icon.png"),
            failed("https://zhanghaowg.com/photo.png"),
        ];
        drop_snapshot_only_failures(&images, &mut failures);
        assert_eq!(failures, vec![failed("https://zhanghaowg.com/photo.png")]);
    }

    #[test]
    fn poster_only_failures_do_not_reach_the_body_hint() {
        // 视频封面借道浏览器抓取失败：只影响视频卡片，不该提示正文缺图。
        let images = vec![
            image("https://example.com/poster.jpg", POSTER_IMAGE_ROLE),
            image("https://example.com/body.jpg", "inline"),
        ];
        let mut failures = vec![
            failed("https://example.com/poster.jpg"),
            failed("https://example.com/body.jpg"),
        ];
        drop_snapshot_only_failures(&images, &mut failures);
        assert_eq!(failures, vec![failed("https://example.com/body.jpg")]);
    }

    #[test]
    fn mixed_role_url_keeps_the_content_failure() {
        // 同一 URL 既是正文图又是样式背景：正文会显示占位，失败必须保留。
        let url = "https://example.com/bg-and-body.png";
        let images = vec![image(url, "inline"), image(url, SNAPSHOT_IMAGE_ROLE)];
        let mut failures = vec![failed(url)];
        drop_snapshot_only_failures(&images, &mut failures);
        assert_eq!(failures, vec![failed(url)]);

        // 角色大小写不敏感（桥载荷是自由字符串）。
        let images = vec![image(url, "Snapshot")];
        let mut failures = vec![failed(url)];
        drop_snapshot_only_failures(&images, &mut failures);
        assert!(failures.is_empty());
    }

    #[test]
    fn other_failures_and_duplicates_survive() {
        let images = vec![
            image("https://example.com/a.png", SNAPSHOT_IMAGE_ROLE),
            image("https://example.com/b.png", "cover"),
        ];
        let mut failures = vec![failed("https://example.com/never-listed.png"), failed("https://example.com/b.png")];
        drop_snapshot_only_failures(&images, &mut failures);
        assert_eq!(failures.len(), 2);
    }

    #[test]
    fn failed_image_urls_are_unique_and_skip_inline_data() {
        let failures = vec![
            failed("https://example.com/template-a.jpg"),
            failed("https://example.com/template-a.jpg"),
            failed("data:image/png;(inline)"),
            failed("https://example.com/template-b.jpg"),
        ];
        assert_eq!(
            unique_failed_image_urls(&failures),
            vec![
                "https://example.com/template-a.jpg".to_string(),
                "https://example.com/template-b.jpg".to_string(),
            ]
        );
    }
}


#[cfg(test)]
mod referer_tests {
    use super::effective_referer;

    #[test]
    fn hotlink_hosts_get_a_stable_primary_referer() {
        assert_eq!(
            effective_referer("https://i0.hdslb.com/bfs/archive/a.jpg", Some("https://b23.tv/x"))
                .as_deref(),
            Some("https://www.bilibili.com/")
        );
        assert_eq!(
            effective_referer("https://sns-img-qc.xhscdn.com/a.jpg", None).as_deref(),
            Some("https://www.xiaohongshu.com/")
        );
    }

    #[test]
    fn wechat_image_hosts_use_the_public_account_referer() {
        for url in [
            "https://mmbiz.qpic.cn/mmbiz_jpg/a/0?wx_fmt=jpeg",
            "https://mmecoa.qpic.cn/mmbiz_png/b/0",
            "https://mmsns.qpic.cn/mmsns/c/0",
            "https://mmbiz.qlogo.cn/mmbiz/d/0",
            "https://wx.qlogo.cn/mmhead/e/0",
            "https://res.wx.qq.com/zh_CN/htmledition/images/f.png",
        ] {
            assert_eq!(
                effective_referer(url, None).as_deref(),
                Some("https://mp.weixin.qq.com/"),
                "{url}"
            );
        }
        // 冒名子域不享受公众号 Referer
        assert_eq!(
            effective_referer("https://evil-mmbiz.qpic.cn/a.jpg", Some("https://example.com/post"))
                .as_deref(),
            Some("https://example.com/post")
        );
        assert_eq!(effective_referer("https://evil-qlogo.cn/a.jpg", None), None);
    }

    #[test]
    fn lookalike_hosts_do_not_get_a_hotlink_referer() {
        assert_eq!(
            effective_referer("https://evil-hdslb.com/a.jpg", Some("https://example.com/post"))
                .as_deref(),
            Some("https://example.com/post")
        );
        assert_eq!(
            effective_referer("https://fake-xhscdn.com/a.jpg", None),
            None
        );
    }

    #[test]
    fn other_hosts_keep_a_valid_page_referer() {
        assert_eq!(
            effective_referer("https://example.com/a.jpg", Some("https://example.com/post"))
                .as_deref(),
            Some("https://example.com/post")
        );
        assert_eq!(
            effective_referer("https://example.com/a.jpg", Some("not a url")),
            None
        );
        assert_eq!(effective_referer("https://example.com/a.jpg", Some("  ")), None);
    }
}
