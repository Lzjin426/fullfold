//! Apple / iCloud 照片日期分组与等高原比例行排版单测。

use fullfold_core::quiet_gallery::QuietImage;

use super::*;

fn photo(rel: &str, mtime: i64, w: u32, h: u32) -> QuietImage {
    QuietImage {
        rel: rel.to_string(),
        name: rel.to_string(),
        mtime,
        width: w,
        height: h,
        ..Default::default()
    }
}

#[::core::prelude::v1::test]
fn utc_ymd_converts_epoch_and_rejects_non_positive() {
    assert_eq!(utc_ymd_from_ms(0), None);
    assert_eq!(utc_ymd_from_ms(-1000), None);
    // 2026-12-17T00:00:00Z = 20804 days * 86400s * 1000ms
    assert_eq!(utc_ymd_from_ms(1_797_465_600_000), Some((2026, 12, 17)));
    // 2024-02-29T12:00:00Z (leap year)
    assert_eq!(utc_ymd_from_ms(1_709_208_000_000), Some((2024, 2, 29)));
}

#[::core::prelude::v1::test]
fn groups_apple_photos_by_day_month_year_and_scope() {
    let items = vec![
        photo("a", 1_797_465_600_000, 1200, 800),  // 2026-12-17
        photo("b", 1_797_469_200_000, 800, 1200),  // 2026-12-17
        photo("c", 1_794_009_600_000, 1000, 1000), // 2026-11-06
        photo("d", 1_709_208_000_000, 1600, 900),  // 2024-02-29
        photo("u", 0, 100, 100),                   // unknown
    ];
    let years = group_apple_indices(&items, AppleDateMode::Year, None, None);
    assert_eq!(years.len(), 3);
    assert_eq!(years[0].key, AppleDateKey::Known(2026, 0, 0));
    assert_eq!(years[0].indices, vec![0, 1, 2]);
    assert_eq!(years[2].key, AppleDateKey::Unknown);

    let months_2026 = group_apple_indices(&items, AppleDateMode::Month, Some(2026), None);
    assert_eq!(months_2026.len(), 2);
    assert_eq!(months_2026[0].key, AppleDateKey::Known(2026, 12, 0));
    assert_eq!(months_2026[1].key, AppleDateKey::Known(2026, 11, 0));

    let days_dec = group_apple_indices(&items, AppleDateMode::Day, Some(2026), Some((2026, 12)));
    assert_eq!(days_dec.len(), 1);
    assert_eq!(days_dec[0].indices, vec![0, 1]);
}

#[::core::prelude::v1::test]
fn justified_rows_preserve_aspect_and_do_not_stretch_single_last_item() {
    let rows = build_justified_rows(&[1.5, 0.75, 1.5, 1.0, 1.5], 600.0, 160.0, 7.0);
    assert!(rows.len() >= 2);
    for row in &rows {
        let h = row[0].2;
        for &(_, w, rh) in row {
            assert_eq!(rh, h);
            assert!(w >= 48.0);
        }
    }
    // 单张末行保持在 target_h 附近，不撑爆高度。
    let single = build_justified_rows(&[1.5], 900.0, 160.0, 7.0);
    assert_eq!(single.len(), 1);
    assert_eq!(single[0][0].2, 160.0);
}

#[::core::prelude::v1::test]
fn date_range_and_year_month_jump_list_reflect_real_timestamps() {
    let items = vec![
        photo("a", 1_797_465_600_000, 1200, 800),  // 2026-12
        photo("b", 1_797_469_200_000, 800, 1200),  // 2026-12
        photo("c", 1_794_009_600_000, 1000, 1000), // 2026-11
        photo("d", 1_709_208_000_000, 1600, 900),  // 2024-02
        photo("u", 0, 100, 100),                   // unknown ignored
    ];
    assert_eq!(
        available_apple_year_months(&items),
        vec![(2026, 12, 2), (2026, 11, 1), (2024, 2, 1)]
    );
    assert_eq!(
        format_apple_date_range(&items, None, None).as_deref(),
        Some("2024年2月 – 2026年12月")
    );
    assert_eq!(
        format_apple_date_range(&items, Some(2026), None).as_deref(),
        Some("2026年11月 – 12月")
    );
    assert_eq!(
        format_apple_date_range(&items, Some(2026), Some((2026, 12))).as_deref(),
        Some("2026年12月")
    );
    assert_eq!(format_apple_date_range(&[], None, None), None);
}

#[::core::prelude::v1::test]
fn parses_and_validates_date_range_inputs() {
    assert_eq!(parse_ymd(""), Ok(None));
    assert_eq!(parse_ymd("   "), Ok(None));
    assert_eq!(parse_ymd("2026-12-17"), Ok(Some((2026, 12, 17))));
    assert_eq!(parse_ymd("2024/2/29"), Ok(Some((2024, 2, 29))));
    assert!(parse_ymd("2025-02-29").is_err());
    assert!(parse_ymd("2026-13-01").is_err());
    assert!(parse_ymd("not-a-date").is_err());

    assert!(validate_date_range(Some((2026, 11, 1)), Some((2026, 12, 1))).is_ok());
    assert!(validate_date_range(Some((2026, 12, 1)), Some((2026, 12, 1))).is_ok());
    assert!(validate_date_range(Some((2026, 12, 2)), Some((2026, 12, 1))).is_err());
    assert_eq!(
        format_active_date_range(Some((2026, 11, 1)), Some((2026, 12, 17))).as_deref(),
        Some("2026-11-01 – 2026-12-17")
    );
    assert_eq!(
        format_active_date_range(Some((2026, 12, 1)), None).as_deref(),
        Some("2026-12-01 起")
    );
    assert_eq!(
        format_active_date_range(None, Some((2026, 12, 1))).as_deref(),
        Some("至 2026-12-01")
    );
}

#[::core::prelude::v1::test]
fn filters_apple_photos_by_date_range_across_modes() {
    let items = vec![
        photo("a", 1_797_465_600_000, 1200, 800),  // 2026-12-17
        photo("b", 1_794_009_600_000, 1000, 1000), // 2026-11-06
        photo("c", 1_709_208_000_000, 1600, 900),  // 2024-02-29
        photo("u", 0, 100, 100),                   // unknown
    ];
    let from = Some((2026, 1, 1));
    let to = Some((2026, 11, 30));
    for mode in [
        AppleDateMode::Day,
        AppleDateMode::Continuous,
        AppleDateMode::Month,
        AppleDateMode::Year,
    ] {
        let groups = group_apple_indices_in_range(&items, mode, None, None, from, to);
        assert_eq!(groups.len(), 1, "mode={mode:?}");
        assert_eq!(groups[0].indices, vec![1], "mode={mode:?}");
    }
    let empty = group_apple_indices_in_range(
        &items,
        AppleDateMode::Day,
        None,
        None,
        Some((2027, 1, 1)),
        None,
    );
    assert!(empty.is_empty());
}

#[::core::prelude::v1::test]
fn apple_media_filter_matches_videos_and_screenshots() {
    let mut pic = photo("p", 1_797_465_600_000, 1200, 800);
    let mut vid = photo("v", 1_797_465_600_000, 1920, 1080);
    vid.is_video = true;
    let mut shot = photo("s", 1_797_465_600_000, 1170, 2532);
    shot.is_screenshot = true;
    pic.favorite = true;
    assert!(AppleMediaFilter::All.matches(&pic) && AppleMediaFilter::All.matches(&vid));
    assert!(AppleMediaFilter::Videos.matches(&vid) && !AppleMediaFilter::Videos.matches(&pic));
    assert!(
        AppleMediaFilter::Screenshots.matches(&shot)
            && !AppleMediaFilter::Screenshots.matches(&pic)
    );
}

#[::core::prelude::v1::test]
fn apple_album_and_imported_filters_and_limited_count() {
    use std::collections::HashSet;
    let mut a = photo("a", 1_797_465_600_000, 1200, 800);
    a.source_id = "L/1".into();
    let mut b = photo("b", 1_797_465_600_000, 1200, 800);
    b.source_id = "L/2".into();
    let mut c = photo("c", 1_797_465_600_000, 1200, 800);
    c.source_id = "L/3".into();
    let album = fullfold_core::apple_photos::ApplePhotoAlbum {
        id: "ALB/1".into(),
        title: "旅行".into(),
        asset_ids: vec!["L/1".into(), "L/2".into(), "L/HIDDEN".into()],
    };
    let visible: HashSet<&str> = ["L/1", "L/2", "L/3"].into_iter().collect();
    assert_eq!(apple_album_visible_count(&album, &visible), 2);
    let album_set: HashSet<&str> = album.asset_ids.iter().map(String::as_str).collect();
    let imported: HashSet<String> = ["L/2".to_string()].into_iter().collect();
    assert!(!apple_image_matches_filters(
        &a,
        AppleMediaFilter::All,
        false,
        Some(&album_set),
        None,
        true,
        &imported
    ));
    assert!(apple_image_matches_filters(
        &b,
        AppleMediaFilter::All,
        false,
        Some(&album_set),
        None,
        true,
        &imported
    ));
    assert!(!apple_image_matches_filters(
        &c,
        AppleMediaFilter::All,
        false,
        Some(&album_set),
        None,
        false,
        &imported
    ));

    let mut shot = photo("s", 1_797_465_600_000, 1170, 2532);
    shot.source_id = "L/4".into();
    shot.is_screenshot = true;
    assert!(!apple_image_matches_filters(
        &shot,
        AppleMediaFilter::All,
        true,
        None,
        None,
        false,
        &imported
    ));
    let recent: HashSet<&str> = ["L/1", "L/4"].into_iter().collect();
    assert!(apple_image_matches_filters(
        &a,
        AppleMediaFilter::All,
        true,
        None,
        Some(&recent),
        false,
        &imported
    ));
    assert!(!apple_image_matches_filters(
        &b,
        AppleMediaFilter::All,
        true,
        None,
        Some(&recent),
        false,
        &imported
    ));

    // 原比例瀑布流：极端长图（1:10）与全景（10:1）保留原比不被 0.4-3.0 裁切；异常尺寸安全回退。
    let cols = build_masonry_columns(&[0.5, 2.0, 1.0], 2, 100.0, 8.0);
    assert_eq!(cols.len(), 2);
    assert_eq!(cols[0], vec![(0, 200.0)]);
    assert_eq!(cols[1], vec![(1, 50.0), (2, 100.0)]);

    let extreme = build_masonry_columns(
        &[0.1, 10.0, f32::NAN, 0.0, -3.0, f32::INFINITY, 1e-6],
        1,
        200.0,
        0.0,
    );
    let hs: Vec<f32> = extreme[0].iter().map(|(_, h)| *h).collect();
    assert_eq!(hs[0], 2000.0, "1:10 长图应保留原比 2000px");
    assert_eq!(hs[1], 20.0, "10:1 全景应保留原比 20px");
    assert_eq!(hs[2], 200.0, "NaN 回退 1:1");
    assert_eq!(hs[3], 200.0, "0 回退 1:1");
    assert_eq!(hs[4], 200.0, "负值回退 1:1");
    assert_eq!(hs[5], 200.0, "Inf 回退 1:1");
    assert_eq!(hs[6], 8192.0, "极小比值受 GPU 安全上限保护");
}

#[::core::prelude::v1::test]
fn justified_rows_preserve_extreme_aspects_and_fit_width() {
    // 1. 单图行：10:1 全景与 1:10 长图
    let pano = build_justified_rows(&[10.0], 600.0, 160.0, 7.0);
    assert_eq!(pano, vec![vec![(0, 600.0, 60.0)]]);
    let tall = build_justified_rows(&[0.1], 600.0, 160.0, 7.0);
    assert_eq!(tall, vec![vec![(0, 16.0, 160.0)]]);

    // 2. 窄窗（220px）全景、长图与常规图均不溢出可用宽度
    for &avail_w in &[220.0_f32, 400.0, 600.0] {
        let mixed = build_justified_rows(
            &[10.0, 1.0, 0.1, 1.5, f32::NAN, 0.0, -2.0, f32::INFINITY],
            avail_w,
            160.0,
            7.0,
        );
        assert!(!mixed.is_empty());
        for row in &mixed {
            let sum_w: f32 = row.iter().map(|(_, w, _)| *w).sum();
            let total_w = sum_w + 7.0 * (row.len().saturating_sub(1) as f32);
            assert!(
                total_w <= avail_w + 0.01,
                "avail_w={avail_w} total_w={total_w} row={row:?}"
            );
            for &(_, w, h) in row {
                assert!(w >= 1.0 && h >= 1.0 && w.is_finite() && h.is_finite());
            }
        }
    }

    // 3. 混排行：10:1 + 1:1 等高且保持原比例
    let mix = build_justified_rows(&[1.0, 10.0], 600.0, 160.0, 7.0);
    let r = &mix[0];
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].2, r[1].2);
    assert!((r[1].1 / r[1].2 - 10.0).abs() < 0.25, "row={r:?}");
    assert!((r[0].1 / r[0].2 - 1.0).abs() < 0.05, "row={r:?}");
}

#[::core::prelude::v1::test]
fn apple_albums_reply_handles_switch_blur_reorder_and_revoke() {
    use fullfold_core::apple_photos::{ApplePhotoAlbum, ApplePhotoAlbumsSnapshot, PhotoPermission};
    let snap = |title: &str| ApplePhotoAlbumsSnapshot {
        albums: vec![ApplePhotoAlbum {
            id: title.into(),
            title: title.into(),
            asset_ids: vec!["L/1".into()],
        }],
        recently_added_ids: vec!["L/1".into()],
    };

    // 1. 切走（repo_matches=false）：复位 albums_loading，不写入数据，不泄露，切回可重读。
    let mut st = crate::state::quiet::ApplePhotosState::default();
    st.permission = PhotoPermission::Authorized;
    st.checked_epoch = 7;
    st.albums_generation = 1;
    st.albums_loading = true;
    assert!(st.settle_albums_reply(1, 7, false, Some(7), Ok(snap("A"))));
    assert!(!st.albums_loading);
    assert!(!st.albums_loaded);
    assert!(st.albums.is_empty());

    // 2. 失焦（fg_epoch=None 或 != epoch）：复位 albums_loading，不写入；复焦后新请求可落地。
    st.albums_generation = 2;
    st.albums_loading = true;
    assert!(st.settle_albums_reply(2, 7, true, None, Ok(snap("B"))));
    assert!(!st.albums_loading);
    assert!(!st.albums_loaded);
    st.checked_epoch = 8;
    st.albums_generation = 3;
    st.albums_loading = true;
    assert!(st.settle_albums_reply(3, 8, true, Some(8), Ok(snap("C"))));
    assert!(!st.albums_loading);
    assert!(st.albums_loaded);
    assert_eq!(st.albums[0].title, "C");

    // 3. 新旧回包乱序：旧代次（3）晚于新请求（4）到达，绝不清除新请求的 albums_loading。
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    st.albums_generation = 4;
    st.albums_loading = true;
    st.albums_cancel = Some(cancel.clone());
    assert!(!st.settle_albums_reply(3, 8, true, Some(8), Ok(snap("STALE"))));
    assert!(st.albums_loading);
    assert_eq!(st.albums[0].title, "C");

    // 4. cancel_album_request 取消在途请求但保留已加载相簿。
    st.cancel_album_request();
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(!st.albums_loading);
    assert!(st.albums_loaded);

    // 5. 撤权：清空 loading 与旧相簿，不泄露。
    st.albums_generation = 6;
    st.albums_loading = true;
    st.permission = PhotoPermission::Denied;
    assert!(st.settle_albums_reply(6, 8, true, Some(8), Ok(snap("SECRET"))));
    assert!(!st.albums_loading);
    assert!(!st.albums_loaded);
    assert!(st.albums.is_empty());
}
