//! 派生显示图：SVG / TIFF / BMP / ICO 入库时保留原文件（数据真相源），
//! 另生成 PNG 渲染副本（`files/render.png`）供缩略图、灯箱与阅读内联展示。
//!
//! SVG 用纯 Rust 的 resvg 栅格化，无 C 依赖；位图格式走 `image` 解码后统一 PNG 编码。

use std::sync::OnceLock;

use image::{DynamicImage, ExtendedColorType, ImageEncoder};
use resvg::{tiny_skia, usvg};

use crate::api::{CoreError, Result};

/// 派生图最大边；超限缩小，避免巨大 TIFF 或 SVG 生成数百 MB 位图。
const MAX_RENDER_EDGE: u32 = 4096;
/// SVG 固有尺寸小于该值时放大渲染，保证灯箱与缩略图清晰。
const SVG_MIN_EDGE: u32 = 1024;
/// SVG 声明尺寸上限，防御异常文件。
const SVG_MAX_INPUT_EDGE: f32 = 16384.0;

/// AVIF/HEIC 本地导入的统一中文提示。
pub(crate) const MODERN_UNSUPPORTED_MESSAGE: &str = "AVIF/HEIC 暂不支持，请转为 PNG/JPG 导入";

/// 一次栅格化的产物。
pub(crate) struct Render {
    /// PNG 编码后的派生图字节。
    pub png: Vec<u8>,
    /// 派生图像素宽。
    pub width: u32,
    /// 派生图像素高。
    pub height: u32,
    /// 派生图色板。
    pub palette: Vec<String>,
}

/// 需要生成 PNG 派生图的原始扩展名。
pub(crate) fn needs_render(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "svg" | "tiff" | "tif" | "bmp" | "ico"
    )
}

/// SVG 没有魔数：扩展名之外再看文档开头是否出现 `<svg`（容忍 BOM、XML 声明、DOCTYPE 与注释）。
pub(crate) fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(64 * 1024)];
    let text = String::from_utf8_lossy(head);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if text.starts_with("<svg") {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    if text.starts_with("<?xml") || text.starts_with("<!--") {
        return lower.contains("<svg");
    }
    if text.starts_with("<!DOCTYPE") {
        // 只认 SVG 的 DOCTYPE：普通 HTML 文档里出现内联 <svg> 不能误判。
        return lower.contains("<!doctype svg");
    }
    false
}

/// AVIF/HEIC（ISO BMFF 容器）或按扩展名明确属于这两类时返回 true。
pub(crate) fn is_modern_unsupported(bytes: &[u8], ext: &str) -> bool {
    if matches!(
        ext.to_ascii_lowercase().as_str(),
        "avif" | "heic" | "heif" | "hif"
    ) {
        return true;
    }
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return false;
    }
    let size = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let end = bytes.len().min(if (8..1024).contains(&size) { size } else { 64 });
    let brands = String::from_utf8_lossy(&bytes[8..end]);
    [
        "avif", "avis", "heic", "heix", "hevc", "hevx", "heim", "heis", "heif", "hif1",
        "mif1",
    ]
    .iter()
    .any(|brand| brands.contains(brand))
}

fn svg_options() -> &'static usvg::Options<'static> {
    // 系统字体扫描只需一次；之后所有 SVG 解析复用同一份字体库。
    static OPTIONS: OnceLock<usvg::Options<'static>> = OnceLock::new();
    OPTIONS.get_or_init(|| {
        let mut options = usvg::Options::default();
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        options.fontdb = std::sync::Arc::new(db);
        options
    })
}

/// 把 SVG 字节栅格化为 PNG；成功返回派生图与像素尺寸、色板。
pub(crate) fn rasterize_svg(bytes: &[u8]) -> Result<Render> {
    let tree = usvg::Tree::from_data(bytes, svg_options())
        .map_err(|e| CoreError::Unsupported(format!("SVG 解析失败：{e}")))?;
    let size = tree.size();
    let (width, height) = (size.width(), size.height());
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err(CoreError::Unsupported("SVG 尺寸无效".to_string()));
    }
    if width > SVG_MAX_INPUT_EDGE || height > SVG_MAX_INPUT_EDGE {
        return Err(CoreError::Unsupported(format!(
            "SVG 尺寸超过 {}px 上限",
            SVG_MAX_INPUT_EDGE as u32
        )));
    }
    let max_edge = width.max(height);
    let scale = if max_edge < SVG_MIN_EDGE as f32 {
        SVG_MIN_EDGE as f32 / max_edge
    } else if max_edge > MAX_RENDER_EDGE as f32 {
        MAX_RENDER_EDGE as f32 / max_edge
    } else {
        1.0
    };
    let pixel_w = (width * scale).round().max(1.0) as u32;
    let pixel_h = (height * scale).round().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(pixel_w, pixel_h)
        .ok_or_else(|| CoreError::Unsupported("SVG 渲染位图分配失败".to_string()))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let png = pixmap
        .encode_png()
        .map_err(|e| CoreError::Unsupported(format!("SVG 派生 PNG 编码失败：{e}")))?;
    // tiny-skia 的像素是预乘 alpha；提色板前先还原直通颜色，避免半透明像素被乘暗。
    let mut rgba = Vec::with_capacity((pixel_w * pixel_h * 4) as usize);
    for pixel in pixmap.pixels() {
        let color = pixel.demultiply();
        rgba.extend_from_slice(&[color.red(), color.green(), color.blue(), color.alpha()]);
    }
    let rgba = image::RgbaImage::from_raw(pixel_w, pixel_h, rgba)
        .ok_or_else(|| CoreError::Unsupported("SVG 位图尺寸不一致".to_string()))?;
    let palette = crate::palette::extract(&DynamicImage::ImageRgba8(rgba));
    Ok(Render {
        png,
        width: pixel_w,
        height: pixel_h,
        palette,
    })
}

/// 已解码位图（TIFF/BMP/ICO）转 PNG 派生图；长边超过上限时等比缩小。
pub(crate) fn render_image(image: &DynamicImage) -> Result<Render> {
    let rendered = if image.width().max(image.height()) > MAX_RENDER_EDGE {
        image.thumbnail(MAX_RENDER_EDGE, MAX_RENDER_EDGE)
    } else {
        image.clone()
    };
    let rgba = rendered.to_rgba8();
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            rgba.as_raw(),
            rgba.width(),
            rgba.height(),
            ExtendedColorType::Rgba8,
        )
        .map_err(|e| CoreError::Unsupported(format!("派生 PNG 编码失败：{e}")))?;
    let palette = crate::palette::extract(&DynamicImage::ImageRgba8(rgba));
    Ok(Render {
        png,
        width: rendered.width(),
        height: rendered.height(),
        palette,
    })
}

#[cfg(test)]
mod tests {
    use super::{is_modern_unsupported, looks_like_svg, rasterize_svg, render_image};

    #[test]
    fn svg_sniffing_accepts_bom_xml_declaration_and_comments() {
        assert!(looks_like_svg(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"));
        assert!(looks_like_svg(
            b"\xef\xbb\xbf<?xml version=\"1.0\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>"
        ));
        assert!(looks_like_svg(
            b"<!-- Generated -->\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>"
        ));
        assert!(looks_like_svg(
            b"<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\">\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>"
        ));
        assert!(!looks_like_svg(b"\x89PNG\r\n\x1a\n"));
        assert!(!looks_like_svg(b"<?xml version=\"1.0\"?><note/>"));
        assert!(!looks_like_svg(b"<!DOCTYPE html><html></html>"));
        // 普通 HTML 里内联 <svg> 不能被当成 SVG 文件。
        assert!(!looks_like_svg(
            b"<!DOCTYPE html><html><body><svg></svg></body></html>"
        ));
    }

    #[test]
    fn modern_containers_are_recognized_by_extension_and_magic() {
        let mut avif = Vec::new();
        avif.extend_from_slice(&32u32.to_be_bytes());
        avif.extend_from_slice(b"ftypavif");
        avif.extend_from_slice(&0u32.to_be_bytes());
        avif.extend_from_slice(b"avifmif1");
        assert!(is_modern_unsupported(&avif, ""));
        let mut generic_heif = Vec::new();
        generic_heif.extend_from_slice(&24u32.to_be_bytes());
        generic_heif.extend_from_slice(b"ftypheif");
        generic_heif.extend_from_slice(&0u32.to_be_bytes());
        generic_heif.extend_from_slice(b"mif1");
        assert!(is_modern_unsupported(&generic_heif, ""));
        assert!(is_modern_unsupported(b"short", "heic"));
        assert!(!is_modern_unsupported(b"\x89PNG\r\n\x1a\n", "png"));
        assert!(!is_modern_unsupported(b"", "jpg"));
    }

    #[test]
    fn svg_rasterizes_to_png_with_reasonable_size() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#3366cc"/></svg>"##;
        let render = rasterize_svg(svg).expect("rasterize");
        // 固有尺寸偏小时放大到长边 1024，保证灯箱清晰。
        assert_eq!(render.width, 1024);
        assert_eq!(render.height, 512);
        let decoded = image::load_from_memory_with_format(&render.png, image::ImageFormat::Png)
            .expect("decode png");
        assert_eq!((decoded.width(), decoded.height()), (1024, 512));
        assert!(!render.palette.is_empty(), "色板不能为空");
    }

    #[test]
    fn translucent_svg_palette_keeps_true_color() {
        // tiny-skia 输出预乘 alpha：若不解预乘直接提色板，红色会被乘成暗红。
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" fill="#ff0000" fill-opacity="0.5"/></svg>"##;
        let render = rasterize_svg(svg).expect("rasterize");
        let color = render.palette.iter().find_map(|hex| {
            let value = hex.strip_prefix('#')?;
            Some((
                u8::from_str_radix(&value[0..2], 16).ok()?,
                u8::from_str_radix(&value[2..4], 16).ok()?,
                u8::from_str_radix(&value[4..6], 16).ok()?,
            ))
        });
        let (red, green, blue) = color.expect("色板不能为空");
        assert!(
            red > 200 && green < 40 && blue < 40,
            "半透明像素色板应保持直通颜色，实际 #{red:02X}{green:02X}{blue:02X}"
        );
    }

    #[test]
    fn broken_svg_is_rejected() {
        assert!(rasterize_svg(b"<svg><rect</svg>").is_err());
        assert!(rasterize_svg(b"").is_err());
    }

    #[test]
    fn oversized_bitmap_is_downscaled_in_render_copy() {
        let image = image::RgbaImage::from_pixel(5000, 2500, image::Rgba([9, 9, 9, 255]));
        let render = render_image(&image::DynamicImage::ImageRgba8(image)).expect("render");
        assert!(render.width.max(render.height) <= 4096);
        assert_eq!((render.width, render.height), (4096, 2048));
    }
}
