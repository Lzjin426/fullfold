//! 缩略图缓存文件名的单一真相源：版本段、尺寸归一化与 `.jpg` / `.png` 扩展解析。
//!
//! 缓存路径由核心生成、由桌面端路径索引与切库封面复用解析，跨文件不得另写一套命名规则。

use crate::config::typography::{
    CLIP_CARD_EDGE_GUTTER, CLIP_FEED_WIDTH_DEFAULT, CLIP_PAD_X,
};

/// 缩略图缓存键版本段；升级版本会让存量黑底旧缓存自动失效。
pub const CACHE_VERSION: &str = "v2";

/// 文章卡片横幅封面的缓存版本段（`-card2-<宽度>`）：与普通缩略图键空间分开，
/// 旧 `-card512` 封面缓存不再被解析命中，首次显示时按需重建。
pub const CARD_COVER_VERSION: &str = "card2";

/// 文章卡片 2.5:1 横幅封面的目标像素宽度：覆盖中栏可拖到最宽 520 时卡片 495 逻辑像素
/// 在 2 倍屏下的需求（990px ≤ 1024）；3 倍屏最宽需求 1485px 超过本档，按已知上限
/// 继续渲染 1024 宽，不额外生成更大档。生成时仍夹紧到原图宽度，绝不放大小图。
pub const CARD_COVER_WIDTH: u32 = 1024;

/// 文章卡片封面沿用的缩略图请求槽位（列表与路径索引按 512 请求，返回横幅封面文件）。
pub const CARD_REQUEST_PX: u32 = 512;

/// 列表文章卡封面在 1 倍屏下的默认显示宽度（逻辑像素）：中栏默认宽 336 减去左右内边距
/// 12×2 与右侧 1px 抗锯齿余量，与 `app::sync_layout` 版式共用同一组 Typography 常量。
/// 中栏可拖宽到 520，最宽卡片 495 逻辑像素（2x 需求 990px，3x 会超过 1024 上限）。
pub const CARD_DISPLAY_WIDTH: f32 =
    CLIP_FEED_WIDTH_DEFAULT as f32 - CLIP_PAD_X * 2.0 - CLIP_CARD_EDGE_GUTTER;

/// 给定显示倍率下文章卡封面至少需要的像素宽度（1x 默认 311，2x 默认 622）。
pub fn card_cover_min_width(scale: f32) -> u32 {
    (CARD_DISPLAY_WIDTH * scale.max(1.0)).ceil() as u32
}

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
    /// 普通缩略图为归一化长边档位（256 / 512 / 1024）；
    /// 文章卡片封面为输出目标宽度（固定 [`CARD_COVER_WIDTH`]）。
    pub px: u32,
    /// 是否为文章卡片居中横幅封面（后缀 `-card2-1024`）。
    pub card_crop: bool,
    /// 文件格式。
    pub format: CacheFormat,
}

/// 生成带版本段的缩略图缓存文件名：`v2-<key>-<mtime>-<px>.jpg|png`，
/// 文章卡片封面为 `v2-<key>-<mtime>-card2-<CARD_COVER_WIDTH>.jpg|png`。
pub fn encode(
    key: &str,
    mtime: i64,
    px: u32,
    card_crop: bool,
    format: CacheFormat,
) -> String {
    if card_crop {
        return encode_card_cover(key, mtime, CARD_COVER_WIDTH, format);
    }
    let px = normalize_px(px);
    format!("{CACHE_VERSION}-{key}-{mtime}-{px}.{}", format.extension())
}

/// 生成文章卡片横幅封面缓存文件名：`v2-<key>-<mtime>-card2-<width>.jpg|png`。
pub fn encode_card_cover(key: &str, mtime: i64, width: u32, format: CacheFormat) -> String {
    format!(
        "{CACHE_VERSION}-{key}-{mtime}-{CARD_COVER_VERSION}-{width}.{}",
        format.extension()
    )
}

/// 解析带版本段的缩略图缓存文件名；旧版无版本段、旧 `-card512`、非 jpg/png 或结构不符一律拒绝。
pub fn decode(name: &str) -> Option<CacheFileName> {
    if name.is_empty()
        || name.contains(['/', '\\', ':', '\n', '\r'])
    {
        return None;
    }
    let (stem, ext) = name.rsplit_once('.')?;
    let format = CacheFormat::from_extension(ext)?;
    let stem = stem.strip_prefix(&format!("{CACHE_VERSION}-"))?;
    let (head, last) = stem.rsplit_once('-')?;
    let last_px = last.parse::<u32>().ok()?;
    let card_suffix = format!("-{CARD_COVER_VERSION}");
    let (base, card_crop) = if let Some(card_head) = head.strip_suffix(&card_suffix) {
        if last_px != CARD_COVER_WIDTH {
            return None;
        }
        (card_head, true)
    } else {
        if !matches!(last_px, 256 | 512 | 1024) {
            return None;
        }
        (head, false)
    };
    let (key, mtime_text) = base.rsplit_once('-')?;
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
        px: last_px,
        card_crop,
        format,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        CacheFormat, CARD_COVER_WIDTH, card_cover_min_width, decode, encode, encode_card_cover,
        normalize_px,
    };
    use crate::config::typography::{
        CLIP_CARD_EDGE_GUTTER, CLIP_FEED_WIDTH_MAX, CLIP_PAD_X,
    };

    #[test]
    fn encode_decode_round_trips_jpeg_png_and_card_cover() {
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
        assert_eq!(card, "v2-abc-9-card2-1024.png");
        let parsed = decode(&card).expect("解析卡片封面");
        assert!(parsed.card_crop);
        assert_eq!(parsed.px, CARD_COVER_WIDTH);
        assert_eq!(parsed.key, "abc");
        assert_eq!(parsed.mtime, 9);
        assert_eq!(
            encode_card_cover("abc", 9, CARD_COVER_WIDTH, CacheFormat::Jpeg),
            "v2-abc-9-card2-1024.jpg"
        );
    }

    #[test]
    fn card_cover_width_covers_one_and_two_x_cards() {
        // 默认中栏卡片 311px：1x 约 311px、2x 约 622px。
        assert_eq!(card_cover_min_width(1.0), 311);
        assert_eq!(card_cover_min_width(2.0), 622);
        assert!(CARD_COVER_WIDTH >= card_cover_min_width(2.0));
        assert_eq!(card_cover_min_width(f32::NAN), 311);
        // 中栏拖到最宽 520（卡片 495）时 2x 需求 990px 仍不超过 1024；3x 的 1485px 是已知上限。
        let widest_card =
            CLIP_FEED_WIDTH_MAX as f32 - CLIP_PAD_X * 2.0 - CLIP_CARD_EDGE_GUTTER;
        assert_eq!(widest_card, 495.0);
        assert_eq!((widest_card * 2.0).ceil() as u32, 990);
        assert!(CARD_COVER_WIDTH >= 990);
        assert!((widest_card * 3.0).ceil() as u32 > CARD_COVER_WIDTH);
    }

    #[test]
    fn legacy_or_malformed_names_are_rejected() {
        for bad in [
            "abc-123-512.jpg",
            "abc-123-512-card512.png",
            "v2-abc-123-512-card512.png",
            "v2-abc-123-700.jpg",
            "v2-abc-123-256-card512.png",
            "v2-abc-9-card2-512.png",
            "v2-abc-9-card2-700.png",
            "v2-abc-x-512.jpg",
            "v2--123-512.jpg",
            "../v2-abc-123-512.png",
            "v2-abc-123-512.webp",
        ] {
            assert!(decode(bad).is_none(), "{bad} 不应被接受");
        }
    }
}
