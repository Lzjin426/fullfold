use super::*;

#[::core::prelude::v1::test]
fn tones_match_latest_eight_color_spec() {
    assert_eq!(COMPACT_FILTER_TONES.len(), 8);
    assert_eq!(COMPACT_FILTER_TONES[0], "#EFBD47");
    assert_eq!(COMPACT_FILTER_TONES[6], "#74A75E");
    assert_eq!(COMPACT_FILTER_TONES[7], "#858890");
}

#[::core::prelude::v1::test]
fn default_and_reverse_order_are_self_consistent_per_axis() {
    for (axis, default, reversed) in [
        (SortAxis::Time, Sort::AddedDesc, Sort::AddedAsc),
        (SortAxis::Title, Sort::TitleAsc, Sort::TitleDesc),
        (SortAxis::Size, Sort::SizeDesc, Sort::SizeAsc),
    ] {
        assert!(sort_is_default_order(default));
        assert!(!sort_is_default_order(reversed));
        assert_eq!(sort_default_for_axis(reversed), default);
        assert_eq!(sort_with(axis, sort_is_desc(default)), default);
        assert_eq!(
            sort_with(sort_axis(default), !sort_is_desc(default)),
            reversed
        );
    }
}

#[::core::prelude::v1::test]
fn color_toggle_is_exclusive_with_orientation_and_clears_on_second_click() {
    use crate::api::OrientationFilter;
    let (ori, colors) = toggle_compact_tone(Some(OrientationFilter::Landscape), &[], "#4D8DE5");
    assert_eq!(ori, None);
    assert_eq!(colors, vec!["#4D8DE5"]);
    let (ori, colors) = toggle_compact_tone(None, &colors, "#4D8DE5");
    assert_eq!(ori, None);
    assert!(colors.is_empty());
}
