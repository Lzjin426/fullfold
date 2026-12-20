//! 剪贴板图片纯处理：SHA-256 指纹、尺寸与原图字节保留、静态缩略图（PNG，内存中）。
//!
//! 不落盘、不联网；耗时的解码/缩略图由调用方放到后台执行器，避免阻塞界面。

use sha2::{Digest, Sha256};

/// 浮条预览缩略图最长边（逻辑像素 ×2 清晰度）。
pub(crate) const PREVIEW_MAX_PX: u32 = 128;

/// 后台准备好的剪贴板图片：`bytes` 保持剪贴板原始字节不做任何重编码。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreparedClipboardImage {
    /// 原始图片字节（与剪贴板内容逐字节一致）。
    pub bytes: Vec<u8>,
    /// 原图内容 SHA-256 十六进制指纹（与核心入库去重口径一致）。
    pub fingerprint: String,
    pub width: u32,
    pub height: u32,
    pub byte_len: u64,
    /// 实际图片格式对应的扩展名（不含点）。
    pub ext: &'static str,
    /// 静态首帧缩略图 PNG 字节，仅用于浮条预览。
    pub preview_png: Vec<u8>,
}

/// 原图字节的 SHA-256 十六进制指纹。
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn format_ext(format: image::ImageFormat) -> Option<&'static str> {
    match format {
        image::ImageFormat::Png => Some("png"),
        image::ImageFormat::Jpeg => Some("jpg"),
        image::ImageFormat::Gif => Some("gif"),
        image::ImageFormat::WebP => Some("webp"),
        image::ImageFormat::Bmp => Some("bmp"),
        image::ImageFormat::Tiff => Some("tiff"),
        image::ImageFormat::Ico => Some("ico"),
        _ => None,
    }
}

/// 解析剪贴板图片：识别真实格式、校验可解码、取尺寸并生成静态预览缩略图。
/// 失败时返回面向用户的简短原因（预览不弹窗，仅用于内部跳过）。
pub(crate) fn prepare(bytes: Vec<u8>) -> Result<PreparedClipboardImage, String> {
    if bytes.is_empty() {
        return Err("剪贴板图片为空".to_string());
    }
    let format = image::guess_format(&bytes).map_err(|_| "无法识别图片格式".to_string())?;
    let ext = format_ext(format).ok_or_else(|| "暂不支持该图片格式".to_string())?;
    let decoded = image::load_from_memory_with_format(&bytes, format)
        .map_err(|error| format!("无法解码图片：{error}"))?;
    let width = decoded.width();
    let height = decoded.height();
    if width == 0 || height == 0 {
        return Err("图片尺寸无效".to_string());
    }
    let preview = if width > PREVIEW_MAX_PX || height > PREVIEW_MAX_PX {
        decoded.thumbnail(PREVIEW_MAX_PX, PREVIEW_MAX_PX)
    } else {
        decoded
    };
    let mut preview_png = Vec::new();
    preview
        .write_to(
            &mut std::io::Cursor::new(&mut preview_png),
            image::ImageFormat::Png,
        )
        .map_err(|error| format!("无法生成缩略图：{error}"))?;
    let fingerprint = sha256_hex(&bytes);
    Ok(PreparedClipboardImage {
        byte_len: bytes.len() as u64,
        bytes,
        fingerprint,
        width,
        height,
        ext,
        preview_png,
    })
}

#[cfg(test)]
#[path = "../tests/unit/clipboard_image_tests.rs"]
mod tests;
