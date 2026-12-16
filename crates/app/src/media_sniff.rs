//! 图片是否「真动图」的容器嗅探：按文件头判断，而不是按扩展名一刀切。
//!
//! - GIF / APNG 扩展名恒定按动图处理（静态回退无损）；
//! - WebP：RIFF 容器里 `VP8X` 的动画标志位或 `ANIM/ANMF` 块才确实是动图；
//! - AVIF：ISO BMFF 兼容品牌含 `avis` 才是动图序列；`avif`/`mif1` 是静态图。
//!
//! 读不到文件（权限 / 竞态）时保守回退为「按扩展名判定」，绝不让静态图误走
//! 动图路径导致打不开灯箱，也不让动图在灯箱里全帧解码。

use std::path::Path;

/// 读文件头的最大字节数：两个容器判定都只需要前几百字节。
const HEAD_BYTES: usize = 512;

/// 扩展名层面就确定是动图的格式。
pub(crate) fn ext_is_always_animated(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "gif" | "apng")
}

/// `ext` 属于「可能动、也可能静」的容器格式（需要嗅探文件头）。
pub(crate) fn ext_needs_sniff(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "webp" | "avif")
}

/// 文件路径是否是真动图；`ext` 传条目记录的扩展名。
/// WebP / AVIF 读头部判断，其余格式沿用扩展名规则。
pub(crate) fn is_animated_image_file(path: &Path, ext: &str) -> bool {
    if ext_is_always_animated(ext) {
        return true;
    }
    let lower = ext.to_ascii_lowercase();
    if !ext_needs_sniff(&lower) {
        return false;
    }
    // 网页演示（wasm）与虚拟素材路径没有本地文件可供嗅探：WebP/AVIF 一律按
    // 静态原图处理，绝不因 `File::open` 失败把 1600px 原图误判成动图打回缩略图。
    #[cfg(target_family = "wasm")]
    {
        return false;
    }
    #[cfg(all(not(target_family = "wasm"), test))]
    if crate::web_demo::is_demo_asset_path(path) {
        return false;
    }
    let bytes = match read_head(path) {
        Some(bytes) => bytes,
        // 读不了文件：保守沿用旧规则（按动图处理），灯箱打不开比误播动图更安全。
        None => return true,
    };
    if lower == "webp" {
        webp_is_animated(&bytes).unwrap_or(true)
    } else {
        avif_is_animated(&bytes).unwrap_or(true)
    }
}

fn read_head(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; HEAD_BYTES];
    let mut filled = 0usize;
    loop {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => {
                filled += n;
                if filled >= HEAD_BYTES {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    buf.truncate(filled);
    Some(buf)
}

/// RIFF/WEBP 动画判定：返回 `None` 表示文件头不完整、无法定论。
/// 静态 WebP 只有 `VP8 `（有损）/`VP8L`（无损）或没有动画位的 `VP8X`。
pub(crate) fn webp_is_animated(bytes: &[u8]) -> Option<bool> {
    if bytes.len() < 16 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return None;
    }
    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let chunk = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        if chunk == b"ANIM" || chunk == b"ANMF" {
            return Some(true);
        }
        if chunk == b"VP8X" {
            // VP8X 载荷第一字节的 bit1 是 animation 标志。
            let flags = *bytes.get(pos + 8)?;
            return Some(flags & 0x02 != 0);
        }
        if matches!(chunk, b"VP8 " | b"VP8L") {
            return Some(false);
        }
        // 跳过当前块（载荷 + 1 字节对齐 padding），继续找。
        let advance = 8 + size + (size & 1);
        if advance == 0 {
            return None;
        }
        pos += advance;
    }
    // 只看到 RIFF 头、还没遇到关键块：交给调用方按动图保守处理。
    None
}

/// AVIF 动画判定：`ftyp` 的兼容品牌里含 `avis` → 动图序列；`avif`/`mif1` → 静态。
pub(crate) fn avif_is_animated(bytes: &[u8]) -> Option<bool> {
    if bytes.len() < 16 || &bytes[4..8] != b"ftyp" {
        return None;
    }
    let box_size = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let brand_end = box_size.max(16).min(bytes.len());
    let mut pos = 8usize;
    let mut compatible: Vec<[u8; 4]> = Vec::new();
    while pos + 4 <= brand_end {
        compatible.push([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
        pos += 4;
    }
    if compatible.iter().any(|b| b == b"avis") {
        return Some(true);
    }
    if compatible
        .iter()
        .any(|b| b == b"avif" || b == b"mif1" || b == b"miaf" || b == b"heic")
    {
        return Some(false);
    }
    None
}

#[cfg(test)]
#[path = "../tests/unit/media_sniff_tests.rs"]
mod tests;
