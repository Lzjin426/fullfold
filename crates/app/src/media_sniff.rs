//! 图片是否「真动图」的唯一嗅探真相源：按文件头判断，而不是按扩展名一刀切。
//!
//! - GIF / APNG 扩展名恒定按动图处理（静态回退无损）；
//! - PNG：首个 `IDAT` 前出现 `acTL` 块即为 APNG（`.png` 扩展同样识别）；
//! - WebP：RIFF 容器里 `VP8X` 的动画标志位或 `ANIM/ANMF` 块才确实是动图；
//! - AVIF：ISO BMFF 兼容品牌含 `avis` 才是动图序列；`avif`/`mif1` 是静态图。
//!
//! 读不到文件（权限 / 竞态）时返回 `Unknown`；调用方必须保守避免直连原件。
//! 统一读取头 64KB，避免 PNG `acTL` 与 WebP 分块阈值分叉。

use std::path::Path;

/// 容器嗅探统一读取的文件头上限。
pub(crate) const HEAD_BYTES: usize = 64 * 1024;

/// 动图格式分类（AVIF 当前没有增量解码器，仍单独保留类别用于回退静态首帧）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AnimatedKind {
    Gif,
    WebP,
    Apng,
    Avif,
}

impl AnimatedKind {
    /// 当前依赖栈是否具备逐帧增量解码器。
    pub(crate) fn is_decodable(self) -> bool {
        !matches!(self, Self::Avif)
    }
}

/// 文件动画三态：静态 / 确认真动图 / 无法判定（读不到或头部不完整）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnimationState {
    Static,
    Animated(AnimatedKind),
    Unknown,
}

/// 扩展名层面就确定是动图的格式。
pub(crate) fn ext_is_always_animated(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "gif" | "apng")
}

/// 扩展名属于「可能动、也可能静」的容器格式（需要嗅探文件头）。
/// PNG 也纳入嗅探，以识别 `.png` 扩展的 APNG。
pub(crate) fn ext_needs_sniff(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "webp" | "avif" | "png")
}

/// 文件路径是否可能为动图（静态返回 false；动图与 Unknown 保守返回 true）。
/// `ext` 传条目记录的扩展名。
pub(crate) fn is_animated_image_file(path: &Path, ext: &str) -> bool {
    !matches!(animation_state_file(path, ext), AnimationState::Static)
}

/// 虚拟演示素材路径（`demo-assets/…` 伪路径或 http(s) 远程 URL）：
/// 本地磁盘没有对应文件，不能拿去做文件头嗅探（全仓唯一定义）。
pub(crate) fn is_demo_asset_path(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    raw.starts_with("demo-assets/")
        || raw.starts_with("demo-assets\\")
        || raw.starts_with("http://")
        || raw.starts_with("https://")
}

/// 读取文件头（最多 [`HEAD_BYTES`]），失败返回 `None`。
pub(crate) fn read_head(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; HEAD_BYTES];
    let mut filled = 0usize;
    let mut reader = std::io::BufReader::new(file);
    loop {
        match reader.read(&mut buf[filled..]) {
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

/// 仅按字节内容判断动图类别（不看扩展名）：GIF / APNG / WebP / AVIF。
pub(crate) fn sniff_animated_bytes(bytes: &[u8]) -> Option<AnimatedKind> {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(AnimatedKind::Gif);
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return png_has_actl(bytes).then_some(AnimatedKind::Apng);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return (webp_is_animated(bytes) == Some(true)).then_some(AnimatedKind::WebP);
    }
    if bytes.len() >= 12
        && &bytes[4..8] == b"ftyp"
        && avif_is_animated(bytes) == Some(true)
    {
        return Some(AnimatedKind::Avif);
    }
    None
}

/// 按扩展名 + 文件头判定动画三态（统一阈值与规则）。
pub(crate) fn animation_state_bytes(ext: &str, bytes: &[u8]) -> AnimationState {
    let lower = ext.to_ascii_lowercase();
    match lower.as_str() {
        "gif" => AnimationState::Animated(AnimatedKind::Gif),
        "apng" => AnimationState::Animated(AnimatedKind::Apng),
        "webp" => match webp_is_animated(bytes) {
            Some(true) => AnimationState::Animated(AnimatedKind::WebP),
            Some(false) => AnimationState::Static,
            None => AnimationState::Unknown,
        },
        "avif" => match avif_is_animated(bytes) {
            Some(true) => AnimationState::Animated(AnimatedKind::Avif),
            Some(false) => AnimationState::Static,
            None => AnimationState::Unknown,
        },
        "png" => match png_animation_flag(bytes) {
            Some(true) => AnimationState::Animated(AnimatedKind::Apng),
            Some(false) => AnimationState::Static,
            None => AnimationState::Unknown,
        },
        _ => AnimationState::Static,
    }
}

/// 从路径 + 扩展名判定动画三态。
pub(crate) fn animation_state_file(path: &Path, ext: &str) -> AnimationState {
    let lower = ext.to_ascii_lowercase();
    if ext_is_always_animated(&lower) {
        return AnimationState::Animated(if lower == "gif" {
            AnimatedKind::Gif
        } else {
            AnimatedKind::Apng
        });
    }
    if !ext_needs_sniff(&lower) {
        return AnimationState::Static;
    }
    // 网页演示（wasm）与虚拟素材路径没有本地文件可供嗅探：按静态处理。
    #[cfg(target_family = "wasm")]
    {
        let _ = path;
        return AnimationState::Static;
    }
    #[cfg(all(not(target_family = "wasm"), test))]
    if is_demo_asset_path(path) {
        return AnimationState::Static;
    }
    match read_head(path) {
        Some(bytes) => {
            let state = animation_state_bytes(&lower, &bytes);
            if lower == "png" && state == AnimationState::Unknown {
                return png_animation_state_seek(path);
            }
            state
        }
        None => AnimationState::Unknown,
    }
}

/// 头部 64KB 内被超大元数据块（如 iCCP/eXIf）挡住时，按 PNG chunk 长度跳转扫描直至 `acTL`/`IDAT`。
#[cfg(not(target_family = "wasm"))]
fn png_animation_state_seek(path: &Path) -> AnimationState {
    use std::io::{Read, Seek, SeekFrom};
    const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let Ok(mut file) = std::fs::File::open(path) else {
        return AnimationState::Unknown;
    };
    let mut sig = [0u8; 8];
    if file.read_exact(&mut sig).is_err() || sig != SIG {
        return AnimationState::Unknown;
    }
    let mut header = [0u8; 8];
    for _ in 0..64 {
        if file.read_exact(&mut header).is_err() {
            return AnimationState::Unknown;
        }
        let len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as i64;
        let kind = &header[4..8];
        if kind == b"acTL" {
            return AnimationState::Animated(AnimatedKind::Apng);
        }
        if kind == b"IDAT" || kind == b"IEND" {
            return AnimationState::Static;
        }
        if file.seek(SeekFrom::Current(len + 4)).is_err() {
            return AnimationState::Unknown;
        }
    }
    AnimationState::Unknown
}

#[cfg(target_family = "wasm")]
fn png_animation_state_seek(_path: &Path) -> AnimationState {
    AnimationState::Static
}

/// PNG 动画三态：首个 `IDAT`/`IEND` 前出现 `acTL` → `Some(true)`；到关键块仍无 → `Some(false)`；
/// 签名/分块不完整无法判定 → `None`。
fn png_animation_flag(bytes: &[u8]) -> Option<bool> {
    const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    if bytes.len() < 16 || bytes[..8] != SIG {
        return None;
    }
    let mut pos = 8usize;
    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes([
            bytes[pos],
            bytes[pos + 1],
            bytes[pos + 2],
            bytes[pos + 3],
        ]) as usize;
        let kind = &bytes[pos + 4..pos + 8];
        if kind == b"acTL" {
            return Some(true);
        }
        if kind == b"IDAT" || kind == b"IEND" {
            return Some(false);
        }
        let next = pos.checked_add(12)?.checked_add(len)?;
        if next <= pos || next > bytes.len() {
            return None;
        }
        pos = next;
    }
    None
}

/// PNG 字节里在首个 `IDAT`/`IEND` 之前出现 `acTL` 块即为 APNG。
pub(crate) fn png_has_actl(bytes: &[u8]) -> bool {
    png_animation_flag(bytes) == Some(true)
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
