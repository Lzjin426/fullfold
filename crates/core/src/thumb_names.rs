//! 缩略图缓存文件名的单一真相源：版本段、尺寸归一化与 `.jpg` / `.png` 扩展解析。
//!
//! 缓存路径由核心生成、由桌面端路径索引与切库封面复用解析，跨文件不得另写一套命名规则。

/// 缩略图缓存键版本段；升级版本会让存量黑底旧缓存自动失效。
pub const CACHE_VERSION: &str = "v2";

/// 允许的三档缩略图尺寸；其它值就近取整。
pub fn normalize_px(px: u32) -> u32 {
    const SIZES: [u32; 3] = [256, 512, 1024];
    SIZES
        .into_iter()
        .min_by_key(|size| size.abs_diff(px))
        .unwrap_or(512)
}

/// 缩略图缓存文件格式：不透明图走 JPEG，真透明图走无损 PNG。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheFormat {
    /// 不透明图的有损 JPEG 缩略图。
    Jpeg,
    /// 带 alpha 的无损 PNG 缩略图。
    Png,
}

impl CacheFormat {
    /// 文件名扩展名（不含点）。
    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }

    /// 从扩展名解析格式；未知扩展返回 `None`。
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext {
            "jpg" => Some(Self::Jpeg),
            "png" => Some(Self::Png),
            _ => None,
        }
    }
}

/// 解析后的缩略图缓存文件名。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheFileName {
    /// 源文件键（sha256 / `vid-<id>` / Quiet 路径哈希）。
    pub key: String,
    /// 源文件修改时间（unix 毫秒），随文件名参与失效判定。
    pub mtime: i64,
    /// 归一化后的缩略图长边档位（256 / 512 / 1024）。
    pub px: u32,
    /// 是否为文章卡片居中横幅裁剪（后缀 `-card512`，仅 512）。
    pub card_crop: bool,
    /// 文件格式。
    pub format: CacheFormat,
}

/// 生成带版本段的缩略图缓存文件名：`v2-<key>-<mtime>-<px>.jpg|png`，
/// 文章卡片裁剪为 `v2-<key>-<mtime>-512-card512.jpg|png`。
pub fn encode(
    key: &str,
    mtime: i64,
    px: u32,
    card_crop: bool,
    format: CacheFormat,
) -> String {
    let px = normalize_px(px);
    let ext = format.extension();
    if card_crop {
        format!("{CACHE_VERSION}-{key}-{mtime}-{px}-card512.{ext}")
    } else {
        format!("{CACHE_VERSION}-{key}-{mtime}-{px}.{ext}")
    }
}

/// 解析带版本段的缩略图缓存文件名；旧版无版本段、非 jpg/png 或结构不符一律拒绝。
pub fn decode(name: &str) -> Option<CacheFileName> {
    if name.is_empty()
        || name.contains(['/', '\\', ':', '\n', '\r'])
    {
        return None;
    }
    let (stem, ext) = name.rsplit_once('.')?;
    let format = CacheFormat::from_extension(ext)?;
    let (stem, card_crop) = match stem.strip_suffix("-card512") {
        Some(base) => (base, true),
        None => (stem, false),
    };
    let (stem, px_text) = stem.rsplit_once('-')?;
    let px = px_text.parse::<u32>().ok()?;
    if !matches!(px, 256 | 512 | 1024) || (card_crop && px != 512) {
        return None;
    }
    let stem = stem.strip_prefix(&format!("{CACHE_VERSION}-"))?;
    let (key, mtime_text) = stem.rsplit_once('-')?;
    if key.is_empty()
        || mtime_text.is_empty()
        || !mtime_text.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let mtime = mtime_text.parse::<i64>().ok()?;
    Some(CacheFileName {
        key: key.to_string(),
        mtime,
        px,
        card_crop,
        format,
    })
}

#[cfg(test)]
mod tests {
    use super::{CacheFormat, decode, encode, normalize_px};

    #[test]
    fn encode_decode_round_trips_jpeg_png_and_card_crop() {
        assert_eq!(normalize_px(100), 256);
        assert_eq!(normalize_px(384), 256, "等距时沿用 min_by_key 取前档");
        assert_eq!(normalize_px(640), 512);
        assert_eq!(normalize_px(900), 1024);
        let jpg = encode("abc123", 1700000000123, 512, false, CacheFormat::Jpeg);
        assert_eq!(jpg, "v2-abc123-1700000000123-512.jpg");
        let parsed = decode(&jpg).expect("解析 jpg");
        assert_eq!(parsed.key, "abc123");
        assert_eq!(parsed.mtime, 1700000000123);
        assert_eq!(parsed.px, 512);
        assert!(!parsed.card_crop);
        assert_eq!(parsed.format, CacheFormat::Jpeg);

        let png = encode("vid-cap_1", 42, 1024, false, CacheFormat::Png);
        assert_eq!(png, "v2-vid-cap_1-42-1024.png");
        assert_eq!(decode(&png).expect("解析 png").format, CacheFormat::Png);

        let card = encode("abc", 9, 512, true, CacheFormat::Png);
        assert_eq!(card, "v2-abc-9-512-card512.png");
        let parsed = decode(&card).expect("解析 card512");
        assert!(parsed.card_crop);
        assert_eq!(parsed.px, 512);
    }

    #[test]
    fn legacy_or_malformed_names_are_rejected() {
        for bad in [
            "abc-123-512.jpg",
            "abc-123-512-card512.png",
            "v2-abc-123-700.jpg",
            "v2-abc-123-256-card512.png",
            "v2-abc-x-512.jpg",
            "v2--123-512.jpg",
            "../v2-abc-123-512.png",
            "v2-abc-123-512.webp",
        ] {
            assert!(decode(bad).is_none(), "{bad} 不应被接受");
        }
    }
}
