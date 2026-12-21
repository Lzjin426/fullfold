//! 剪贴板图片纯处理：SHA-256 指纹、尺寸与原图字节保留、静态缩略图（PNG，内存中）。
//!
//! 不落盘、不联网；耗时的解码/缩略图由调用方放到后台执行器，避免阻塞界面。

use std::path::{Path, PathBuf};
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

/// 剪贴板图片候选载荷：直接字节（截图 / 网页复制）或刚复制的本地图片文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClipboardImageInput {
    Bytes(Vec<u8>),
    File(PathBuf),
}

/// 解析剪贴板候选：文件回退在后台线程读取，避免阻塞主窗口激活事件。
pub(crate) fn prepare_input(input: ClipboardImageInput) -> Result<PreparedClipboardImage, String> {
    match input {
        ClipboardImageInput::Bytes(bytes) => prepare(bytes),
        ClipboardImageInput::File(path) => {
            let bytes = std::fs::read(&path).map_err(|error| format!("无法读取图片文件：{error}"))?;
            prepare(bytes)
        }
    }
}

/// 剪贴板「复制图片文件」支持的后缀集合（与 `prepare` 可解码格式对齐，大小写不敏感）。
pub(crate) fn is_supported_image_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico"
    )
}

/// 从剪贴板 `ExternalPaths` 中挑出第一个真实存在的图片文件。
pub(crate) fn pick_image_file(paths: &[PathBuf]) -> Option<PathBuf> {
    paths
        .iter()
        .find(|path| is_supported_image_path(path) && path.is_file())
        .cloned()
}

/// 字节候选的会话内快速源 id（与 GPUI `Image::id` 的用途一致，不用于内容指纹）。
#[cfg(windows)]
pub(crate) fn source_id_bytes(bytes: &[u8]) -> u64 {
    let digest = Sha256::digest(bytes);
    let mut head = [0u8; 8];
    head.copy_from_slice(&digest[..8]);
    u64::from_le_bytes(head)
}

/// 文件候选的会话内源 id：路径 + 大小 + 修改时间；文件内容更新后会得到新 id。
pub(crate) fn source_id_file(path: &Path) -> u64 {
    let mut hasher = Sha256::new();
    hasher.update(path.as_os_str().as_encoded_bytes());
    if let Ok(meta) = std::fs::metadata(path) {
        hasher.update(meta.len().to_le_bytes());
        if let Ok(modified) = meta.modified()
            && let Ok(since) = modified.duration_since(std::time::UNIX_EPOCH)
        {
            hasher.update(since.as_nanos().to_le_bytes());
        }
    }
    let digest = hasher.finalize();
    let mut head = [0u8; 8];
    head.copy_from_slice(&digest[..8]);
    u64::from_le_bytes(head)
}

/// Windows `CF_DIB` / `CF_DIBV5` → 可独立解码的 BMP 字节。
///
/// 关键点：`BITMAPINFOHEADER`（40 字节）的 `BI_BITFIELDS` 掩码位于头后 12 字节，
/// `BI_ALPHABITFIELDS` 位于头后 16 字节；而 `BITMAPV2/V3/V4/V5` 头的掩码已内含在
/// 头结构里，不能再额外跳过。旧 GPUI 读取器对所有 `compression == 3` 都额外加 12，
/// 会让 V4/V5 头的 DIB 像素起点偏移 12 字节并导致解码失败。
#[cfg(any(windows, test))]
pub(crate) fn dib_to_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes(dib[0..4].try_into().ok()?) as usize;
    if header_size < 40 || header_size > dib.len() {
        return None;
    }
    let bit_count = u16::from_le_bytes(dib[14..16].try_into().ok()?);
    let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);
    let mut compression_out = compression;
    let extra_mask_bytes = if header_size == 40 {
        match compression {
            3 => 12usize,
            6 => {
                // BI_ALPHABITFIELDS：image crate 不认 6，改按三通道 BI_BITFIELDS 读，
                // 仍按头后 16 字节（RGB + A 掩码）跳过像素起点。
                compression_out = 3;
                16usize
            }
            _ => 0,
        }
    } else {
        0
    };
    let color_table_bytes = if bit_count <= 8 {
        let colors_used = u32::from_le_bytes(dib[32..36].try_into().ok()?) as usize;
        let colors = if colors_used == 0 {
            1usize.checked_shl(u32::from(bit_count))?
        } else {
            colors_used
        };
        colors.checked_mul(4)?
    } else {
        0
    };
    let pixel_offset = 14usize
        .checked_add(header_size)?
        .checked_add(extra_mask_bytes)?
        .checked_add(color_table_bytes)?;
    if pixel_offset > 14 + dib.len() {
        return None;
    }
    let file_size = 14usize.checked_add(dib.len())?;
    let file_size_u32 = u32::try_from(file_size).ok()?;
    let pixel_offset_u32 = u32::try_from(pixel_offset).ok()?;
    let mut bmp = Vec::with_capacity(file_size);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size_u32.to_le_bytes());
    bmp.extend_from_slice(&[0u8; 4]);
    bmp.extend_from_slice(&pixel_offset_u32.to_le_bytes());
    let dib_start = bmp.len();
    bmp.extend_from_slice(dib);
    if compression_out != compression {
        bmp[dib_start + 16..dib_start + 20].copy_from_slice(&compression_out.to_le_bytes());
    }
    Some(bmp)
}

#[cfg(test)]
#[path = "../tests/unit/clipboard_image_tests.rs"]
mod tests;
