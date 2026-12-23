//! 透明图展示判定：网格柔性卡片表面与预览棋盘格的唯一判定入口。
//!
//! - 网格/外部图库缩略图由 core 决定格式：只有含真实透明像素的源图才输出 `.png`
//!   （不透明图继续 `.jpg`），因此直接按缩略图扩展名判定、零额外磁盘 IO；
//!   Quiet 的 SVG 原图直接交给 GPUI，也纳入透明候选。
//! - 详情/快看/对照窗展示原图或派生图：按文件头嗅探 PNG/WebP 等是否带 alpha 通道，
//!   并以文件指纹（长度 + mtime）缓存；不透明图即便文件带 alpha 通道也会被自身遮住。

use std::path::Path;

use crate::PreviewAssetState;

/// 网格/外部图库缩略图是否落在干净柔和的透明卡片表面底色上。
pub(crate) fn thumb_shows_transparent_surface(path: Option<&Path>) -> bool {
    path.and_then(extension_lower)
        .is_some_and(|ext| matches!(ext.as_str(), "png" | "svg"))
}

/// 预览路径是否可能包含透明像素（按文件头判定，带指纹缓存）。
pub(crate) fn path_may_have_transparency(path: &Path) -> bool {
    let ext = extension_lower(path).unwrap_or_default();
    #[cfg(target_family = "wasm")]
    {
        let _ = path;
        ext_may_be_transparent(&ext)
    }
    #[cfg(not(target_family = "wasm"))]
    {
        #[cfg(test)]
        if crate::web_demo::is_demo_asset_path(path) {
            return ext_may_be_transparent(&ext);
        }
        let Some(stamp) = crate::animated_images::FileStamp::of(path) else {
            return ext_may_be_transparent(&ext);
        };
        if let Some(verdict) = cached_probe_get(path, stamp) {
            return verdict;
        }
        let Some(head) = crate::media_sniff::read_head(path) else {
            return ext_may_be_transparent(&ext);
        };
        let verdict = probe_bytes(&head, &ext);
        cached_probe_put(path, stamp, verdict);
        verdict
    }
}

/// 预览资源状态（Ready / Underlay）当前实际显示的图像是否应垫棋盘格。
/// 无法直接显示而回退到静态首帧时以真实显示的资源判定；Loading / Missing / Placeholder 不垫。
pub(crate) fn preview_asset_has_transparency(asset: &PreviewAssetState) -> bool {
    match asset {
        PreviewAssetState::Ready { path, underlay } => {
            if crate::animated_images::needs_static_fallback(path) {
                underlay
                    .as_deref()
                    .is_some_and(path_may_have_transparency)
            } else {
                path_may_have_transparency(path)
            }
        }
        PreviewAssetState::Underlay(path) => path_may_have_transparency(path),
        _ => false,
    }
}

/// 预览全阶段透明判定：Ready/Underlay 以真实文件头/显示资源为准；
/// Loading / Placeholder 尚无实际路径时按条目原始扩展名判定「候选透明」，
/// 让透明图从打开第一帧就铺方案 A 棋盘格，绝不先露黑 palette 占位底。
pub(crate) fn preview_asset_has_transparency_with_source_ext(
    asset: &PreviewAssetState,
    source_ext: Option<&str>,
) -> bool {
    match asset {
        PreviewAssetState::Loading | PreviewAssetState::Placeholder => source_ext
            .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
            .is_some_and(|ext| ext_may_be_transparent(&ext)),
        _ => preview_asset_has_transparency(asset),
    }
}

fn extension_lower(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
}

pub(crate) fn ext_may_be_transparent(ext: &str) -> bool {
    matches!(
        ext,
        "png" | "apng" | "webp" | "gif" | "svg" | "avif"
    )
}

/// 仅凭文件头判定透明可能性：PNG 看 IHDR alpha 通道或 `tRNS`，WebP 看 VP8X/ALPH/VP8L，
/// GIF/SVG 直接视为可能透明（不透明像素会盖住棋盘格）。
fn probe_bytes(bytes: &[u8], ext: &str) -> bool {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return png_may_have_alpha(bytes);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return webp_may_have_alpha(bytes);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return true;
    }
    if ext == "svg" || bytes_look_like_svg(bytes) {
        return true;
    }
    ext_may_be_transparent(ext)
}

fn bytes_look_like_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(4096)];
    let text = String::from_utf8_lossy(head);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    text.starts_with("<svg")
        || ((text.starts_with("<?xml") || text.starts_with("<!--") || text.starts_with("<!DOCTYPE"))
            && text.to_ascii_lowercase().contains("<svg"))
}

fn png_may_have_alpha(bytes: &[u8]) -> bool {
    if bytes.len() < 26 {
        return false;
    }
    match bytes[25] {
        4 | 6 => true,
        0 | 2 | 3 => png_has_trns(bytes),
        _ => false,
    }
}

fn png_has_trns(bytes: &[u8]) -> bool {
    let mut pos = 8usize;
    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes([
            bytes[pos],
            bytes[pos + 1],
            bytes[pos + 2],
            bytes[pos + 3],
        ]) as usize;
        let kind = &bytes[pos + 4..pos + 8];
        if kind == b"tRNS" {
            return true;
        }
        if kind == b"IDAT" || kind == b"IEND" {
            return false;
        }
        let Some(next) = pos.checked_add(12).and_then(|v| v.checked_add(len)) else {
            return false;
        };
        if next <= pos || next > bytes.len() {
            return false;
        }
        pos = next;
    }
    false
}

fn webp_may_have_alpha(bytes: &[u8]) -> bool {
    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let kind = &bytes[pos..pos + 4];
        let len = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let payload = pos + 8;
        match kind {
            b"VP8X" => {
                if bytes
                    .get(payload)
                    .is_some_and(|flags| flags & 0x10 != 0)
                {
                    return true;
                }
            }
            b"ALPH" => return true,
            b"VP8L" => {
                if payload + 5 <= bytes.len() && bytes[payload] == 0x2f {
                    let bits = u32::from_le_bytes([
                        bytes[payload + 1],
                        bytes[payload + 2],
                        bytes[payload + 3],
                        bytes[payload + 4],
                    ]);
                    if (bits >> 28) & 1 == 1 {
                        return true;
                    }
                }
            }
            _ => {}
        }
        let Some(next) = pos
            .checked_add(8)
            .and_then(|v| v.checked_add(len))
            .and_then(|v| v.checked_add(len & 1))
        else {
            break;
        };
        if next <= pos || next > bytes.len() {
            break;
        }
        pos = next;
    }
    false
}

#[cfg(not(target_family = "wasm"))]
struct TransparencyProbe {
    stamp: crate::animated_images::FileStamp,
    transparent: bool,
}

#[cfg(not(target_family = "wasm"))]
struct TransparencyCache {
    entries: std::collections::HashMap<std::path::PathBuf, TransparencyProbe>,
    order: std::collections::VecDeque<std::path::PathBuf>,
}

#[cfg(not(target_family = "wasm"))]
const TRANSPARENCY_CACHE_CAP: usize = 1024;

#[cfg(not(target_family = "wasm"))]
fn transparency_cache() -> &'static std::sync::Mutex<TransparencyCache> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<TransparencyCache>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        std::sync::Mutex::new(TransparencyCache {
            entries: std::collections::HashMap::new(),
            order: std::collections::VecDeque::new(),
        })
    })
}

#[cfg(not(target_family = "wasm"))]
fn cached_probe_get(
    path: &Path,
    stamp: crate::animated_images::FileStamp,
) -> Option<bool> {
    let cache = transparency_cache().lock().ok()?;
    let hit = cache.entries.get(path)?;
    (hit.stamp == stamp).then_some(hit.transparent)
}

#[cfg(not(target_family = "wasm"))]
fn cached_probe_put(
    path: &Path,
    stamp: crate::animated_images::FileStamp,
    transparent: bool,
) {
    let Ok(mut cache) = transparency_cache().lock() else {
        return;
    };
    if cache.entries.contains_key(path) {
        cache.entries.insert(
            path.to_path_buf(),
            TransparencyProbe { stamp, transparent },
        );
        return;
    }
    if cache.entries.len() >= TRANSPARENCY_CACHE_CAP
        && let Some(old) = cache.order.pop_front()
    {
        cache.entries.remove(&old);
    }
    cache.entries.insert(
        path.to_path_buf(),
        TransparencyProbe { stamp, transparent },
    );
    cache.order.push_back(path.to_path_buf());
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::png::PngEncoder;
    use image::codecs::webp::WebPEncoder;
    use image::{ExtendedColorType, ImageEncoder, Rgb, RgbImage, Rgba, RgbaImage};

    fn png_rgba(alpha: u8) -> Vec<u8> {
        let img = RgbaImage::from_pixel(4, 4, Rgba([255, 0, 0, alpha]));
        let mut out = Vec::new();
        PngEncoder::new(&mut out)
            .write_image(img.as_raw(), 4, 4, ExtendedColorType::Rgba8)
            .unwrap();
        out
    }

    fn png_rgb() -> Vec<u8> {
        let img = RgbImage::from_pixel(4, 4, Rgb([10, 20, 30]));
        let mut out = Vec::new();
        PngEncoder::new(&mut out)
            .write_image(img.as_raw(), 4, 4, ExtendedColorType::Rgb8)
            .unwrap();
        out
    }

    fn webp_rgba(alpha: u8) -> Vec<u8> {
        let img = RgbaImage::from_pixel(4, 4, Rgba([10, 20, 30, alpha]));
        let mut out = Vec::new();
        WebPEncoder::new_lossless(&mut out)
            .write_image(img.as_raw(), 4, 4, ExtendedColorType::Rgba8)
            .unwrap();
        out
    }

    fn webp_rgb() -> Vec<u8> {
        let img = RgbImage::from_pixel(4, 4, Rgb([10, 20, 30]));
        let mut out = Vec::new();
        WebPEncoder::new_lossless(&mut out)
            .write_image(img.as_raw(), 4, 4, ExtendedColorType::Rgb8)
            .unwrap();
        out
    }

    #[test]
    fn png_and_webp_headers_detect_alpha_channel() {
        assert!(probe_bytes(&png_rgba(0), "png"));
        assert!(probe_bytes(&png_rgba(128), "png"));
        // 带 alpha 通道但完全不透明的 PNG 仍视为可能有透明（不透明图自身会盖住棋盘格）。
        assert!(probe_bytes(&png_rgba(255), "png"));
        assert!(!probe_bytes(&png_rgb(), "png"));
        assert!(probe_bytes(&webp_rgba(128), "webp"));
        assert!(!probe_bytes(&webp_rgb(), "webp"), "无 alpha 通道的 VP8L 不应误判带 alpha");
        assert!(!probe_bytes(&[0xFF, 0xD8, 0xFF, 0xE0], "jpg"));
        assert!(probe_bytes(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>", "svg"));
    }

    #[test]
    fn grid_surface_only_targets_png_and_quiet_svg() {
        assert!(thumb_shows_transparent_surface(Some(Path::new(
            "/cache/thumbs/v2-abc-1-512.png"
        ))));
        assert!(thumb_shows_transparent_surface(Some(Path::new("/quiet/logo.svg"))));
        assert!(!thumb_shows_transparent_surface(Some(Path::new(
            "/cache/thumbs/v2-abc-1-512.jpg"
        ))));
        assert!(!thumb_shows_transparent_surface(None));
    }

    #[test]
    fn preview_asset_checks_rendered_path_and_skips_non_ready_states() {
        let dir = std::env::temp_dir().join(format!(
            "fullfold-transparency-unit-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("a.png");
        let jpg = dir.join("b.jpg");
        std::fs::write(&png, png_rgba(0)).unwrap();
        std::fs::write(&jpg, [0xFF, 0xD8, 0xFF, 0xE0]).unwrap();
        assert!(preview_asset_has_transparency(&PreviewAssetState::Ready {
            path: png.clone(),
            underlay: None,
        }));
        assert!(!preview_asset_has_transparency(&PreviewAssetState::Ready {
            path: jpg.clone(),
            underlay: None,
        }));
        assert!(preview_asset_has_transparency(&PreviewAssetState::Underlay(png)));
        assert!(!preview_asset_has_transparency(&PreviewAssetState::Loading));
        assert!(!preview_asset_has_transparency(&PreviewAssetState::Placeholder));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loading_and_placeholder_guess_transparency_from_source_ext() {
        for ext in ["png", "PNG", ".webp", "gif", "apng", "svg", "avif"] {
            assert!(
                preview_asset_has_transparency_with_source_ext(
                    &PreviewAssetState::Loading,
                    Some(ext)
                ),
                "Loading 阶段 {ext} 应视为候选透明"
            );
            assert!(
                preview_asset_has_transparency_with_source_ext(
                    &PreviewAssetState::Placeholder,
                    Some(ext)
                ),
                "Placeholder 阶段 {ext} 应视为候选透明"
            );
        }
        for ext in ["jpg", "jpeg", "bmp", "tiff", "webm", ""] {
            assert!(!preview_asset_has_transparency_with_source_ext(
                &PreviewAssetState::Loading,
                Some(ext)
            ));
            assert!(!preview_asset_has_transparency_with_source_ext(
                &PreviewAssetState::Placeholder,
                Some(ext)
            ));
        }
        assert!(!preview_asset_has_transparency_with_source_ext(
            &PreviewAssetState::Loading,
            None
        ));
        assert!(!preview_asset_has_transparency_with_source_ext(
            &PreviewAssetState::Placeholder,
            None
        ));
        // Missing 仍走缺失兜底，不因源格式提示误铺棋盘格。
        assert!(!preview_asset_has_transparency_with_source_ext(
            &PreviewAssetState::Missing("gone".into()),
            Some("png")
        ));
    }
}

#[cfg(test)]
#[path = "../tests/unit/transparency_contrast_tests.rs"]
mod contrast_tests;
