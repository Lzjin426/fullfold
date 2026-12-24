//! catalog 512px 预览图生成：复用 `thumb` 的解码、EXIF 方向、透明检测与编码逻辑。
//!
//! 规则（见 `docs/SYNC-MOBILE-CONTRACT.md` 第 5 节）：长边目标 512px、小图不放大、
//! 等比缩放；真透明图输出带 alpha 的 PNG，不透明图输出 JPEG 80；缓存复用
//! `.fullfold/cache/thumbs/`（键含 sha256 类键 + 源文件 mtime + 512 档位，派生层可删重建）。

use std::path::Path;

use crate::sync::catalog::CatalogPreviewFormat;
use crate::sync::protocol::{sha256_hex, ProtocolError};
use crate::thumb;
use crate::thumb_names::CacheFormat;

/// 预览图长边目标（契约允许 256–512，桌面固定在 512 以平衡清晰度与体积）。
pub const PREVIEW_LONG_EDGE: u32 = 512;

/// 生成结果：`bytes` 可直接按 `sha256` 内容寻址上传到 `o/<sha256>`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewImage {
    /// 预览图完整字节。
    pub bytes: Vec<u8>,
    /// `bytes` 的 SHA-256 小写十六进制。
    pub sha256: String,
    /// `bytes` 的字节长度。
    pub bytes_len: usize,
    /// 预览图像素宽。
    pub w: u32,
    /// 预览图像素高。
    pub h: u32,
    /// 实际编码格式（与 `bytes` 内容一致）。
    pub format: CatalogPreviewFormat,
}

/// 生成或读取 512px 预览图。
///
/// `cache_key` 应包含内容身份（如原图 sha256 或按来源路径派生的 sha256），
/// `mtime` 为源文件修改时间（Unix 毫秒）；缓存命中时读回字节与首次直接生成逐字节一致。
/// 解码失败返回错误；调用方（catalog 构建）应将其降级为 `preview: null`。
pub fn generate_preview(
    root: &Path,
    source: &Path,
    cache_key: &str,
    mtime: i64,
) -> Result<PreviewImage, ProtocolError> {
    let encoded = match thumb::ensure_encoded(root, source, cache_key, mtime, PREVIEW_LONG_EDGE) {
        Ok(encoded) => encoded,
        Err(ensure_error) => {
            // 缓存目录不可写（如只读图库）时仍直接编码返回，失败才视为解码失败。
            thumb::encode_thumbnail(source, PREVIEW_LONG_EDGE).map_err(|_| {
                ProtocolError::Io(format!(
                    "预览生成失败 {}：{ensure_error}",
                    source.display()
                ))
            })?
        }
    };
    let format = match encoded.format {
        CacheFormat::Png => CatalogPreviewFormat::Png,
        CacheFormat::Jpeg => CatalogPreviewFormat::Jpeg,
    };
    let sha256 = sha256_hex(&encoded.bytes);
    Ok(PreviewImage {
        bytes_len: encoded.bytes.len(),
        bytes: encoded.bytes,
        sha256,
        w: encoded.width,
        h: encoded.height,
        format,
    })
}
