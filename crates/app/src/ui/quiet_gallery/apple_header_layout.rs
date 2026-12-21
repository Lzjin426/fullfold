//! 按中栏当前宽度扣除两端系统安全区。日期、筛选和历史共用同一份收纳决策。
use crate::ui::metrics::*;

pub(crate) const APPLE_NARROW_CONTENT_W: f32 = 760.;
pub(super) const PAIR_W: f32 = 68.;
const DATE_W: f32 = 120.;
const SHORT_DATE_W: f32 = 88.;
const MERGE_FILTER_BELOW: f32 = 300.;

#[derive(Debug, Clone, Copy)]
pub(super) struct AppleHeaderLayout {
    pub narrow: bool,
    pub gap: f32,
    pub date_gap: f32,
    pub date_w: f32,
    pub short_date: bool,
    pub merge_filter: bool,
    pub merge_history: bool,
}

pub(super) fn plan_apple_header(
    content: f32,
    safe: f32,
    sidebar_button: bool,
) -> AppleHeaderLayout {
    let narrow = content < APPLE_NARROW_CONTENT_W;
    let gap = if narrow { SPACE_4 } else { SPACE_6 };
    let date_gap = if narrow { gap } else { SPACE_12 };
    let net = (content - safe).max(0.);
    let merge_filter = net < MERGE_FILTER_BELOW;
    let filter = if merge_filter {
        0.
    } else if narrow {
        TOOLBAR_PILL_SINGLE_W + gap
    } else {
        PAIR_W + gap
    };
    let sidebar = if sidebar_button {
        TOOLBAR_PILL_SINGLE_W + gap
    } else {
        0.
    };
    // 折叠侧栏后，300px 附近可能刚好少一个按钮宽。优先保留可点击的日期和筛选。
    let free = net - sidebar - PAIR_W - filter - gap;
    let merge_history = free < PAIR_W + date_gap + SHORT_DATE_W && merge_filter;
    let available = free - if merge_history { 0. } else { PAIR_W + date_gap };
    let short_date = merge_filter || available < DATE_W - SPACE_16;
    let target = if short_date { SHORT_DATE_W } else { DATE_W };
    AppleHeaderLayout {
        narrow,
        gap,
        date_gap,
        date_w: target.min(available.max(0.)),
        short_date,
        merge_filter,
        merge_history,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_fits_inspector_animation_and_platform_insets() {
        for sidebar in [false, true] {
            for safe in [32., 100., 170.] {
                for net in 144..=1400 {
                    let plan = plan_apple_header(net as f32 + safe, safe, sidebar);
                    let mut used = PAIR_W + plan.gap + plan.date_w;
                    if !plan.merge_filter {
                        used += plan.gap
                            + if plan.narrow {
                                TOOLBAR_PILL_SINGLE_W
                            } else {
                                PAIR_W
                            };
                    }
                    if !plan.merge_history {
                        used += PAIR_W + plan.date_gap;
                    }
                    if sidebar {
                        used += TOOLBAR_PILL_SINGLE_W + plan.gap;
                    }
                    assert!(used <= net as f32, "{net} {plan:?}");
                    assert!(plan.date_w >= TOOLBAR_PILL_H);
                    assert_eq!(plan.merge_filter, net < 300);
                    assert_eq!(plan.narrow, net as f32 + safe < 760.);
                }
            }
        }
        assert_eq!(plan_apple_header(760., 32., true).date_w, 120.);
        assert_eq!(plan_apple_header(331., 32., true).date_w, 88.);
        assert!(plan_apple_header(250., 32., false).merge_history);
    }
}
