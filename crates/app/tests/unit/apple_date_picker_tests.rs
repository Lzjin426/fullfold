//! iCloud 日期选择器纯模型回归：4×3 月份网格、年份步进、方向键几何、快捷预设与日期校验边界。

use super::*;
use crate::i18n::Lang;
use crate::ui::quiet_gallery_view::apple_timeline::{parse_ymd, validate_date_inputs};

#[::core::prelude::v1::test]
fn available_years_are_deduped_newest_first() {
    let yms = vec![(2025, 12, 1), (2026, 12, 5), (2026, 1, 2), (2022, 8, 1)];
    assert_eq!(available_years(&yms), vec![2026, 2025, 2022]);
    assert!(available_years(&[]).is_empty());
}

#[::core::prelude::v1::test]
fn initial_year_prefers_selected_scope_then_anchor_then_latest_then_today() {
    assert_eq!(
        picker_initial_year(Some((2024, 7)), Some(2025), Some(2026), Some(2026), 2027),
        2024
    );
    assert_eq!(
        picker_initial_year(None, Some(2025), Some(2026), Some(2026), 2027),
        2025
    );
    assert_eq!(
        picker_initial_year(None, None, Some(2026), Some(2025), 2027),
        2026
    );
    assert_eq!(
        picker_initial_year(None, None, None, Some(2025), 2027),
        2025
    );
    assert_eq!(picker_initial_year(None, None, None, None, 2027), 2027);
}

#[::core::prelude::v1::test]
fn year_stepping_stops_at_boundaries_and_bridges_missing_years() {
    let years = [2026, 2025, 2022];
    assert_eq!(step_picker_year(&years, 2026, true), Some(2025));
    assert_eq!(step_picker_year(&years, 2026, false), None);
    assert_eq!(step_picker_year(&years, 2025, true), Some(2022));
    assert_eq!(step_picker_year(&years, 2025, false), Some(2026));
    assert_eq!(step_picker_year(&years, 2022, true), None);
    assert_eq!(step_picker_year(&years, 2022, false), Some(2025));
    // 浏览年份不在有素材列表里时向相邻可用年份靠拢。
    assert_eq!(step_picker_year(&years, 2024, true), Some(2022));
    assert_eq!(step_picker_year(&years, 2024, false), Some(2025));
    assert_eq!(step_picker_year(&years, 2027, true), Some(2026));
    assert_eq!(step_picker_year(&years, 2027, false), None);
    assert_eq!(step_picker_year(&years, 2021, true), None);
    assert_eq!(step_picker_year(&years, 2021, false), Some(2022));
    assert_eq!(step_picker_year(&[], 2026, true), None);
    assert_eq!(step_picker_year(&[], 2026, false), None);
}

#[::core::prelude::v1::test]
fn month_grid_is_twelve_cells_with_real_counts_and_selection() {
    let yms = vec![(2026, 12, 5), (2026, 1, 2), (2025, 3, 9)];
    let cells = month_grid(2026, &yms, Some((2026, 12)));
    assert_eq!(cells.len(), GRID_COLS * GRID_ROWS);
    assert_eq!(cells[11].month, 12);
    assert_eq!(cells[11].count, 5);
    assert!(cells[11].has_assets && cells[11].selected);
    assert_eq!(cells[0].count, 2);
    assert!(cells[0].has_assets && !cells[0].selected);
    assert!(!cells[1].has_assets && cells[1].count == 0 && !cells[1].selected);
    // 选中其他年份的月份不会误亮当前年份。
    let other = month_grid(2025, &yms, Some((2026, 1)));
    assert!(other[2].has_assets && !other[2].selected);
    assert_eq!(other.iter().filter(|c| c.selected).count(), 0);
    // 无素材年份整屏禁用。
    let empty = month_grid(2020, &yms, Some((2020, 6)));
    assert!(empty.iter().all(|c| !c.has_assets && c.count == 0));
    assert!(empty[5].selected);
}

#[::core::prelude::v1::test]
fn grid_neighbor_moves_four_columns_without_wrapping() {
    let cols = GRID_COLS;
    assert_eq!(grid_neighbor(0, 12, cols, GridMove::Left), None);
    assert_eq!(grid_neighbor(0, 12, cols, GridMove::Up), None);
    assert_eq!(grid_neighbor(0, 12, cols, GridMove::Right), Some(1));
    assert_eq!(grid_neighbor(0, 12, cols, GridMove::Down), Some(4));
    assert_eq!(grid_neighbor(3, 12, cols, GridMove::Right), None);
    assert_eq!(grid_neighbor(3, 12, cols, GridMove::Down), Some(7));
    assert_eq!(grid_neighbor(5, 12, cols, GridMove::Left), Some(4));
    assert_eq!(grid_neighbor(5, 12, cols, GridMove::Right), Some(6));
    assert_eq!(grid_neighbor(5, 12, cols, GridMove::Up), Some(1));
    assert_eq!(grid_neighbor(5, 12, cols, GridMove::Down), Some(9));
    assert_eq!(grid_neighbor(8, 12, cols, GridMove::Left), None);
    assert_eq!(grid_neighbor(8, 12, cols, GridMove::Right), Some(9));
    assert_eq!(grid_neighbor(8, 12, cols, GridMove::Down), None);
    assert_eq!(grid_neighbor(11, 12, cols, GridMove::Left), Some(10));
    assert_eq!(grid_neighbor(11, 12, cols, GridMove::Right), None);
    // 年份视图多于三行，最后一行不满时仍按四列几何。
    assert_eq!(grid_neighbor(11, 14, cols, GridMove::Down), None);
    assert_eq!(grid_neighbor(10, 14, cols, GridMove::Down), None);
    assert_eq!(grid_neighbor(8, 14, cols, GridMove::Down), Some(12));
    assert_eq!(grid_neighbor(11, 13, cols, GridMove::Down), None);
    assert_eq!(grid_neighbor(12, 13, cols, GridMove::Right), None);
    assert_eq!(grid_neighbor(0, 12, 0, GridMove::Right), None);
    assert_eq!(grid_neighbor(12, 12, cols, GridMove::Left), None);
    assert_eq!(GridMove::from_key("left"), Some(GridMove::Left));
    assert_eq!(GridMove::from_key("right"), Some(GridMove::Right));
    assert_eq!(GridMove::from_key("up"), Some(GridMove::Up));
    assert_eq!(GridMove::from_key("down"), Some(GridMove::Down));
    assert_eq!(GridMove::from_key("enter"), None);
}

#[::core::prelude::v1::test]
fn presets_compute_inclusive_ranges_across_months_and_leap_years() {
    let today = (2026, 12, 22);
    assert_eq!(
        preset_range(DatePreset::Last7Days, today),
        ((2026, 12, 16), (2026, 12, 22))
    );
    assert_eq!(
        preset_range(DatePreset::Last30Days, today),
        ((2026, 11, 23), (2026, 12, 22))
    );
    assert_eq!(
        preset_range(DatePreset::ThisYear, today),
        ((2026, 1, 1), (2026, 12, 31))
    );
    assert_eq!(
        preset_range(DatePreset::Last7Days, (2024, 3, 1)),
        ((2024, 2, 24), (2024, 3, 1))
    );
    assert_eq!(
        preset_range(DatePreset::Last7Days, (2026, 3, 1)),
        ((2026, 2, 23), (2026, 3, 1))
    );
    assert_eq!(
        preset_range(DatePreset::Last30Days, (2026, 1, 1)),
        ((2025, 12, 3), (2026, 1, 1))
    );
    assert_eq!(add_days((2024, 2, 28), 1), (2024, 2, 29));
    assert_eq!(add_days((2025, 2, 28), 1), (2025, 3, 1));
    assert_eq!(add_days((2026, 12, 31), 1), (2027, 1, 1));
}

#[::core::prelude::v1::test]
fn active_preset_requires_matching_both_sides() {
    let today = (2026, 12, 22);
    let (from, to) = preset_range(DatePreset::Last7Days, today);
    assert_eq!(active_preset(Some(from), Some(to), today), Some(DatePreset::Last7Days));
    assert_eq!(active_preset(Some(from), None, today), None);
    assert_eq!(active_preset(None, Some(to), today), None);
    assert_eq!(
        active_preset(Some((2026, 12, 15)), Some((2026, 12, 22)), today),
        None
    );
    let (y1, y2) = preset_range(DatePreset::ThisYear, today);
    assert_eq!(active_preset(Some(y1), Some(y2), today), Some(DatePreset::ThisYear));
}

#[::core::prelude::v1::test]
fn all_dates_pill_only_lit_when_every_date_scope_is_clear() {
    assert!(all_dates_selected(None, None, None, None));
    assert!(!all_dates_selected(Some((2026, 1, 1)), None, None, None));
    assert!(!all_dates_selected(None, Some((2026, 1, 1)), None, None));
    assert!(!all_dates_selected(None, None, Some(2026), None));
    assert!(!all_dates_selected(None, None, None, Some((2026, 1))));
}

#[::core::prelude::v1::test]
fn month_labels_follow_interface_language() {
    assert_eq!(picker_month_label_for(Lang::ZhCn, 1), "1月");
    assert_eq!(picker_month_label_for(Lang::ZhCn, 12), "12月");
    assert_eq!(picker_month_label_for(Lang::En, 1), "Jan");
    assert_eq!(picker_month_label_for(Lang::En, 12), "Dec");
}

#[::core::prelude::v1::test]
fn date_inputs_accept_single_side_same_day_slash_and_bounds() {
    assert_eq!(validate_date_inputs("", ""), Ok((None, None)));
    assert_eq!(
        validate_date_inputs("2026-12-17", ""),
        Ok((Some((2026, 12, 17)), None))
    );
    assert_eq!(
        validate_date_inputs("", "2026/12/17"),
        Ok((None, Some((2026, 12, 17))))
    );
    assert_eq!(
        validate_date_inputs("1900-01-01", "2999-12-31"),
        Ok((Some((1900, 1, 1)), Some((2999, 12, 31))))
    );
    assert_eq!(
        validate_date_inputs("2024/2/29", "2024/2/29"),
        Ok((Some((2024, 2, 29)), Some((2024, 2, 29))))
    );
    assert_eq!(
        validate_date_inputs("2026-12-17", "2026-12-17"),
        Ok((Some((2026, 12, 17)), Some((2026, 12, 17))))
    );
    assert_eq!(parse_ymd(" 2026-01-02 "), Ok(Some((2026, 1, 2))));
}

#[::core::prelude::v1::test]
fn invalid_date_inputs_report_clear_errors() {
    for raw in [
        "1899-12-31",
        "3000-01-01",
        "2025-02-29",
        "2026-13-01",
        "2026-00-10",
        "2026-04-31",
        "2026-1",
        "2026/12/17/1",
        "not-a-date",
    ] {
        assert_eq!(parse_ymd(raw), Err("日期格式请用 YYYY-MM-DD"), "{raw}");
    }
    assert_eq!(
        validate_date_inputs("2026-12-02", "2026-12-01"),
        Err("结束日期应晚于或等于开始日期")
    );
    assert_eq!(
        validate_date_inputs("bad", ""),
        Err("日期格式请用 YYYY-MM-DD")
    );
}
