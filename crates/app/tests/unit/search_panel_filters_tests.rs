//! 搜索第四版组合筛选字段的纯逻辑回归。

use crate::api::{ItemKind, ItemSummary};
use crate::ui::search_panel::{
    ColorBucket, FilterRating, FilterSite, FilterTime, ImageSizeBucket, PanelFilters,
    classify_color_hex, item_site_bucket, matches_time,
};

fn panel_item(id: &str, kind: ItemKind) -> ItemSummary {
    ItemSummary {
        id: id.to_string(),
        title: id.to_string(),
        kind,
        ext: "png".to_string(),
        width: 3000,
        height: 2000,
        bytes: 1,
        added_at: 1_700_000_000_000,
        favorite: false,
        tags: Vec::new(),
        palette: Vec::new(),
        source_url: None,
        author: None,
        excerpt: None,
        reading_min: 0,
        duration_ms: 0,
        expected_bytes: None,
        read: true,
        highlight_count: 0,
        has_cover: false,
        platform: None,
        video_ready: false,
        site_icon: None,
        origin: None,
        rating: 0,
        is_live_photo: false,
        live_photo_video: None,
    }
}

#[test]
fn color_buckets_classify_sample_palette_and_palette_match() {
    assert_eq!(classify_color_hex("#3985dc"), Some(ColorBucket::Blue));
    assert_eq!(classify_color_hex("#ffffff"), Some(ColorBucket::White));
    assert_eq!(classify_color_hex("#fff"), Some(ColorBucket::White));
    assert_eq!(classify_color_hex("#ed913b"), Some(ColorBucket::Orange));
    assert_eq!(classify_color_hex("#ebc855"), Some(ColorBucket::Yellow));
    assert_eq!(classify_color_hex("#69a483"), Some(ColorBucket::Green));
    assert_eq!(classify_color_hex("#d95d62"), Some(ColorBucket::Red));
    assert_eq!(classify_color_hex("#343639"), Some(ColorBucket::Black));
    assert_eq!(classify_color_hex("not-a-color"), None);

    let mut item = panel_item("img", ItemKind::Image);
    item.palette = vec!["#3985dc".into(), "#ffffff".into()];
    let filters = PanelFilters {
        color: Some(ColorBucket::Blue),
        ..Default::default()
    };
    assert!(filters.matches(&item));
    let filters = PanelFilters {
        color: Some(ColorBucket::Red),
        ..Default::default()
    };
    assert!(!filters.matches(&item));
}

#[test]
fn site_filter_uses_real_source_url_and_platform() {
    let mut item = panel_item("a", ItemKind::Article);
    item.source_url = Some("https://www.xiaohongshu.com/explore/abc".into());
    assert_eq!(item_site_bucket(&item), Some(FilterSite::Xiaohongshu));
    let mut x = panel_item("x", ItemKind::Video);
    x.platform = Some("x".into());
    assert_eq!(item_site_bucket(&x), Some(FilterSite::X));
    let mut other = panel_item("w", ItemKind::Article);
    other.source_url = Some("https://example.com/post".into());
    assert_eq!(item_site_bucket(&other), Some(FilterSite::Web));
    let unknown = panel_item("none", ItemKind::Image);
    assert_eq!(item_site_bucket(&unknown), None);
}

#[test]
fn time_rating_and_ext_filters_follow_real_fields() {
    use chrono::{Local, TimeZone};
    let now = Local
        .with_ymd_and_hms(2026, 12, 19, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let today = Local
        .with_ymd_and_hms(2026, 12, 19, 8, 0, 0)
        .unwrap()
        .timestamp_millis();
    let days_ago = Local
        .with_ymd_and_hms(2026, 12, 15, 8, 0, 0)
        .unwrap()
        .timestamp_millis();
    let last_month = Local
        .with_ymd_and_hms(2026, 11, 20, 8, 0, 0)
        .unwrap()
        .timestamp_millis();
    assert!(matches_time(today, now, FilterTime::Today));
    assert!(matches_time(today, now, FilterTime::Last7Days));
    assert!(!matches_time(days_ago, now, FilterTime::Today));
    assert!(matches_time(days_ago, now, FilterTime::Last7Days));
    assert!(!matches_time(days_ago, now, FilterTime::LastMonth));
    assert!(matches_time(last_month, now, FilterTime::LastMonth));
    assert!(!matches_time(last_month, now, FilterTime::Last7Days));

    let mut item = panel_item("img", ItemKind::Image);
    item.ext = "jpeg".into();
    item.rating = 4;
    item.added_at = today;
    let filters = PanelFilters {
        ext: Some("JPG"),
        size: Some(ImageSizeBucket::Large),
        time: Some(FilterTime::Today),
        rating: Some(FilterRating::FourPlus),
        ..Default::default()
    };
    assert!(filters.matches_at(&item, now));
    let mut five = filters.clone();
    five.rating = Some(FilterRating::Five);
    assert!(!five.matches_at(&item, now));
    let mut png = item.clone();
    png.ext = "png".into();
    assert!(!filters.matches_at(&png, now));
}
