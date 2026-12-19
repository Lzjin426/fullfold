//! 搜索面板组合筛选的真实字段与匹配逻辑（第四版精修稿 8 项筛选条件）。
//!
//! 仅使用索引摘要里真实存在的字段：来源、站点、色板、方向、像素、格式、收藏时间、评分；
//! 缺失的核心索引不在这里伪造。

use crate::api::ItemSummary;
use crate::color_space::hex_to_hsv;

/// 图片方向（按真实宽高比）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageOrientation {
    Landscape,
    Portrait,
    Square,
}

impl ImageOrientation {
    pub const ALL: [Self; 3] = [Self::Landscape, Self::Portrait, Self::Square];
    pub fn label(self) -> &'static str {
        match self {
            Self::Landscape => crate::i18n::t("横图"),
            Self::Portrait => crate::i18n::t("竖图"),
            Self::Square => crate::i18n::t("方图"),
        }
    }
}

/// 像素分桶。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageSizeBucket {
    Large,
    Small,
}

impl ImageSizeBucket {
    pub const ALL: [Self; 2] = [Self::Large, Self::Small];
    pub fn label(self) -> &'static str {
        match self {
            Self::Large => crate::i18n::t("400 万以上"),
            Self::Small => crate::i18n::t("400 万以下"),
        }
    }
}

/// 精修稿格式筛选（JPG / PNG，JPEG 归一为 JPG）。
pub const FILTER_EXTS: [&str; 2] = ["JPG", "PNG"];

/// 网站筛选：小红书 / X / 其余网页。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterSite {
    Xiaohongshu,
    X,
    Web,
}

impl FilterSite {
    pub const ALL: [Self; 3] = [Self::Xiaohongshu, Self::X, Self::Web];
    pub fn label(self) -> &'static str {
        match self {
            Self::Xiaohongshu => crate::i18n::t("小红书"),
            Self::X => "X",
            Self::Web => crate::i18n::t("网页"),
        }
    }
}

/// 色板主色（7 色圆点）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorBucket {
    Blue,
    White,
    Orange,
    Yellow,
    Green,
    Red,
    Black,
}

impl ColorBucket {
    pub const ALL: [Self; 7] = [
        Self::Blue,
        Self::White,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Red,
        Self::Black,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Self::Blue => "蓝",
            Self::White => "白",
            Self::Orange => "橙",
            Self::Yellow => "黄",
            Self::Green => "绿",
            Self::Red => "红",
            Self::Black => "黑",
        }
    }
    pub fn label(self) -> &'static str {
        crate::i18n::t(self.key())
    }
    /// 精修稿 7 色圆点色值。
    pub fn swatch(self) -> &'static str {
        match self {
            Self::Blue => "#3985dc",
            Self::White => "#ffffff",
            Self::Orange => "#ed913b",
            Self::Yellow => "#ebc855",
            Self::Green => "#69a483",
            Self::Red => "#d95d62",
            Self::Black => "#343639",
        }
    }
}

/// 收藏时间筛选（按真实 `added_at` 本地日历分桶）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterTime {
    Today,
    Last7Days,
    LastMonth,
}

impl FilterTime {
    pub const ALL: [Self; 3] = [Self::Today, Self::Last7Days, Self::LastMonth];
    pub fn label(self) -> &'static str {
        match self {
            Self::Today => crate::i18n::t("今天"),
            Self::Last7Days => crate::i18n::t("近 7 天"),
            Self::LastMonth => crate::i18n::t("上个月"),
        }
    }
}

/// 评分筛选（真实 `ItemSummary.rating`，外部只读图为 0）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterRating {
    ThreePlus,
    FourPlus,
    Five,
}

impl FilterRating {
    pub const ALL: [Self; 3] = [Self::ThreePlus, Self::FourPlus, Self::Five];
    pub fn min_stars(self) -> u8 {
        match self {
            Self::ThreePlus => 3,
            Self::FourPlus => 4,
            Self::Five => 5,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::ThreePlus => crate::i18n::t("3 星以上"),
            Self::FourPlus => crate::i18n::t("4 星以上"),
            Self::Five => crate::i18n::t("5 星"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PanelFilters {
    pub site: Option<FilterSite>,
    pub color: Option<ColorBucket>,
    pub orientation: Option<ImageOrientation>,
    pub size: Option<ImageSizeBucket>,
    pub ext: Option<&'static str>,
    pub time: Option<FilterTime>,
    pub rating: Option<FilterRating>,
}

impl PanelFilters {
    pub fn is_active(&self) -> bool {
        self.site.is_some()
            || self.color.is_some()
            || self.orientation.is_some()
            || self.size.is_some()
            || self.ext.is_some()
            || self.time.is_some()
            || self.rating.is_some()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// 非图片条目字段无法判定的条件（正文命中预览用）。
    pub fn has_image_only(&self) -> bool {
        self.color.is_some()
            || self.orientation.is_some()
            || self.size.is_some()
            || self.ext.is_some()
            || self.rating.is_some()
    }

    pub fn matches(&self, item: &ItemSummary) -> bool {
        self.matches_at(item, now_ms())
    }

    pub fn matches_at(&self, item: &ItemSummary, now_ms: i64) -> bool {
        if let Some(site) = self.site
            && item_site_bucket(item) != Some(site)
        {
            return false;
        }
        if let Some(color) = self.color
            && !item_has_color(item, color)
        {
            return false;
        }
        if let Some(orient) = self.orientation && !matches_orientation(item, orient) {
            return false;
        }
        if let Some(ext) = self.ext && !matches_ext(item, ext) {
            return false;
        }
        if let Some(bucket) = self.size && !matches_size(item, bucket) {
            return false;
        }
        if let Some(time) = self.time && !matches_time(item.added_at, now_ms, time) {
            return false;
        }
        if let Some(rating) = self.rating && item.rating.min(5) < rating.min_stars() {
            return false;
        }
        true
    }
}

fn matches_orientation(item: &ItemSummary, orient: ImageOrientation) -> bool {
    if item.width == 0 || item.height == 0 {
        return false;
    }
    let r = item.width as f32 / item.height as f32;
    match orient {
        ImageOrientation::Landscape => r > 1.05,
        ImageOrientation::Portrait => r < 0.95,
        ImageOrientation::Square => (0.95..=1.05).contains(&r),
    }
}

fn matches_ext(item: &ItemSummary, ext: &str) -> bool {
    let norm = match item.ext.to_ascii_uppercase().as_str() {
        "JPEG" => "JPG".to_string(),
        other => other.to_string(),
    };
    norm == ext
}

fn matches_size(item: &ItemSummary, bucket: ImageSizeBucket) -> bool {
    if item.width == 0 || item.height == 0 {
        return false;
    }
    let px_total = u64::from(item.width) * u64::from(item.height);
    match bucket {
        ImageSizeBucket::Large => px_total >= 4_000_000,
        ImageSizeBucket::Small => px_total < 4_000_000,
    }
}

/// 条目站点归类：仅认真实来源链接/视频平台；无站点信息的条目不匹配任何站点。
pub fn item_site_bucket(item: &ItemSummary) -> Option<FilterSite> {
    if let Some(name) = crate::site_name(item.source_url.as_deref()) {
        let name = name.trim();
        if !name.is_empty() {
            return Some(match name {
                "小红书" => FilterSite::Xiaohongshu,
                "X" => FilterSite::X,
                _ => FilterSite::Web,
            });
        }
    }
    let plat = item.platform.as_deref()?.trim().to_ascii_lowercase();
    match plat.as_str() {
        "xiaohongshu" => Some(FilterSite::Xiaohongshu),
        "x" | "twitter" => Some(FilterSite::X),
        "" => None,
        _ => Some(FilterSite::Web),
    }
}

/// 单个色号归类到 7 色圆点；支持 `#RGB` 与 `#RRGGBB`。
pub fn classify_color_hex(hex: &str) -> Option<ColorBucket> {
    let raw = hex.trim().trim_start_matches('#');
    let expanded = if raw.len() == 3 && raw.chars().all(|c| c.is_ascii_hexdigit()) {
        raw.chars().flat_map(|c| [c, c]).collect::<String>()
    } else {
        raw.to_string()
    };
    let hsv = hex_to_hsv(&expanded)?;
    if hsv.s < 0.18 && hsv.v >= 0.70 {
        return Some(ColorBucket::White);
    }
    if hsv.v < 0.24 {
        return Some(ColorBucket::Black);
    }
    let h = hsv.h;
    if h < 15.0 || h >= 340.0 {
        Some(ColorBucket::Red)
    } else if h < 38.0 {
        Some(ColorBucket::Orange)
    } else if h < 70.0 {
        Some(ColorBucket::Yellow)
    } else if h < 165.0 {
        Some(ColorBucket::Green)
    } else if h < 265.0 {
        Some(ColorBucket::Blue)
    } else {
        None
    }
}

pub fn item_has_color(item: &ItemSummary, bucket: ColorBucket) -> bool {
    item.palette
        .iter()
        .filter_map(|hex| classify_color_hex(hex))
        .any(|c| c == bucket)
}

/// 收藏时间分桶：今天 = 同一本地日历日；近 7 天含今天；上个月 = 上一个本地日历月。
pub fn matches_time(added_at_ms: i64, now_ms: i64, bucket: FilterTime) -> bool {
    use chrono::{Datelike, Local, TimeZone};
    let Some(now) = Local.timestamp_millis_opt(now_ms).single() else {
        return false;
    };
    let Some(added) = Local.timestamp_millis_opt(added_at_ms).single() else {
        return false;
    };
    let same_day = now.year() == added.year()
        && now.month() == added.month()
        && now.day() == added.day();
    match bucket {
        FilterTime::Today => same_day,
        FilterTime::Last7Days => {
            let now_day = now.date_naive();
            let added_day = added.date_naive();
            let diff = (now_day - added_day).num_days();
            (0..7).contains(&diff)
        }
        FilterTime::LastMonth => {
            let (py, pm) = if now.month() == 1 {
                (now.year() - 1, 12)
            } else {
                (now.year(), now.month() - 1)
            };
            added.year() == py && added.month() == pm
        }
    }
}

/// 测试与确定性调用使用的当前毫秒时间。
pub fn now_ms() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
#[path = "../../../tests/unit/search_panel_filters_tests.rs"]
mod tests;
