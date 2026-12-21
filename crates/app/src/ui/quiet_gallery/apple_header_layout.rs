//! iCloud 照片单行顶栏的响应式宽度预算。
//!
//! 顶栏只使用正常 flex 行排布，不用绝对定位居中标题覆盖左右控件：本模块按内容宽度
//! 优先折叠次要信息（视图标签、按钮文字、标题只读胶囊、日期范围），保证按钮组始终
//! 落在可用宽度内且彼此不重叠；宽度估算按当前语言的实际文案计算，英文更长时自动放宽。

use crate::i18n::{Lang, translate_for};
use crate::ui::menu::est_text_width;

/// 窄窗阈值：切换 48px 顶栏高度并隐藏日期范围。
pub(crate) const APPLE_NARROW_CONTENT_W: f32 = 760.0;
/// 标题 / 只读标识胶囊的预算宽度上限。
pub(crate) const TITLE_PILL_W: f32 = 196.0;
/// 常规宽度下面包屑至少保留的可见宽度。
pub(crate) const MIN_CRUMB_W: f32 = 112.0;
/// 窄窗（全部按钮折叠为图标态）下至少保留的面包屑宽度；512px Limited 仍可保留 ~95px。
pub(crate) const MIN_CRUMB_W_NARROW: f32 = 88.0;
/// 有日期范围筛选时，面包屑需要的最小宽度（年月路径 + 范围胶囊）。
const MIN_CRUMB_WITH_RANGE: f32 = 260.0;

const HEADER_GAP: f32 = 6.0;
const TIGHT_GAP: f32 = 4.0;
const RIGHT_GROUP_GAP_W: f32 = 6.0;
const HIST_PILL_W: f32 = 68.0;
const SIDEBAR_OPEN_EXTRA_W: f32 = 42.0;
const TABS_COMPACT_W: f32 = 60.0;
const MENU_SEP_W: f32 = 1.0;
const GROUP_COMPACT_W: f32 = 100.0;
const SAVER_ICON_W: f32 = 30.0;
const LIMITED_ICON_W: f32 = 30.0;
/// 右侧胶囊组内刷新 / 检查器按钮及边框、间距的固定宽度。
const ACTIONS_TAIL_W: f32 = 72.0;
const ACTIONS_EXTRA_GAP_W: f32 = 2.0;
const COMPACT_TABS_BELOW_W: f32 = 900.0;
const COMPACT_ACTIONS_BELOW_W: f32 = 840.0;
const COMPACT_LIMITED_ACTIONS_BELOW_W: f32 = 940.0;
/// 英文文案更长：更早折叠视图标签，并延后展开受限管理按钮。
const COMPACT_TABS_BELOW_W_EN: f32 = 920.0;
const COMPACT_LIMITED_ACTIONS_BELOW_W_EN: f32 = 1140.0;

/// 视图切换标签的展示文案：只保留图标 + 文案（窄窗为纯图标），
/// 绝不夹带计数数字，保证选中 / 未选中态胶囊宽度完全一致、切换零跳变。
pub(crate) fn apple_view_tab_label(lang: Lang, label: &'static str) -> &'static str {
    translate_for(lang, label)
}

/// 单个视图切换标签的文本 + 图标宽度（不含任何计数占位）。
fn view_tab_text_w(lang: Lang, label: &'static str) -> f32 {
    est_text_width(apple_view_tab_label(lang, label), 12.5)
}

/// 视图切换全宽预算：按当前语言的两个标签估算（左右内边距 10×2 + 图标 12.5 + 间距 5 + 文案）。
fn tabs_full_w(lang: Lang) -> f32 {
    let all = view_tab_text_w(lang, "全部照片");
    let fav = view_tab_text_w(lang, "个人收藏");
    let tab = |label: f32| 20.0 + 12.5 + 5.0 + label;
    // 分段外壳左右内边距 2×2 + 两标签间距 2 + 2px 余量。
    (4.0 + 2.0 + tab(all) + tab(fav)).ceil() + 2.0
}

/// 浏览方式 / 日期 / 筛选三按钮全宽预算：按当前语言最长标签估算。
fn grouping_full_w(lang: Lang) -> f32 {
    let mode = ["按年", "按月", "按日", "连续"]
        .into_iter()
        .map(|label| est_text_width(translate_for(lang, label), 12.0))
        .fold(0.0f32, f32::max);
    let date = est_text_width(translate_for(lang, "日期"), 12.0);
    let filter = est_text_width(translate_for(lang, "筛选"), 12.0);
    // 每个按钮：左右内边距 8×2 + 图标 15 + 间距 6 + 文案。
    let btn = |label: f32| 16.0 + 15.0 + 6.0 + label;
    // 胶囊外壳左右内边距 2×2 + 两间距 2×2 + 边框 2 + 3px 余量。
    (10.0 + btn(mode) + btn(date) + btn(filter)).ceil() + 3.0
}

/// 受限管理按钮全宽预算：按当前语言文案估算。
fn limited_full_w(lang: Lang) -> f32 {
    let label = est_text_width(translate_for(lang, "管理可访问照片"), 12.0);
    // 左右内边距 8×2 + 图标 14 + 间距 6 + 2px 余量。
    (36.0 + label).ceil() + 2.0
}

/// 自动加载 / 省流量按钮文案全宽预算：取两种状态中较长者。
fn saver_label_w(lang: Lang) -> f32 {
    let auto = est_text_width(translate_for(lang, "自动加载"), 12.0);
    let saver = est_text_width(translate_for(lang, "省流量"), 12.0);
    // 左右内边距 6×2 + 云图标 17 + 间距 7 + 2px 余量。
    (36.0 + auto.max(saver)).ceil() + 2.0
}

/// 一次顶栏布局决策：哪些次要信息折叠为图标态或纯文本截断。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AppleHeaderLayout {
    /// 窄窗：48px 高度 + 隐藏日期范围。
    pub narrow: bool,
    /// 视图切换只留图标，给标题和右侧按钮让位。
    pub compact_tabs: bool,
    /// 按日 / 日期 / 筛选 / 受限管理只留图标。
    pub compact_actions: bool,
    /// 显示标题 + 数量 + 只读标识胶囊。
    pub show_title: bool,
    /// 自动加载 / 省流量按钮显示文字（否则只留图标）。
    pub show_saver_label: bool,
    /// 显示当前日期范围胶囊。
    pub show_date_range: bool,
    /// 顶栏主 flex 间距（窄窗时收紧）。
    pub bar_gap: f32,
    /// 面包屑可用的剩余宽度（负数表示按钮组仍溢出，仅极端窄窗出现）。
    pub crumb_budget: f32,
}

/// 计算顶栏响应式布局；`left_pad` / `right_pad` 为 macOS 交通灯与窗口控制安全边距。
pub(crate) fn plan_apple_header(
    content_w: f32,
    left_pad: f32,
    right_pad: f32,
    limited: bool,
    has_date_range: bool,
    sidebar_collapsed: bool,
    lang: Lang,
) -> AppleHeaderLayout {
    let content_w = content_w.max(1.0);
    let inner_w = (content_w - left_pad.max(0.0) - right_pad.max(0.0)).max(0.0);
    let narrow = content_w < APPLE_NARROW_CONTENT_W;
    let compact_tabs_below = if lang == Lang::En {
        COMPACT_TABS_BELOW_W_EN
    } else {
        COMPACT_TABS_BELOW_W
    };
    let compact_limited_below = if lang == Lang::En {
        COMPACT_LIMITED_ACTIONS_BELOW_W_EN
    } else {
        COMPACT_LIMITED_ACTIONS_BELOW_W
    };
    let compact_tabs = content_w < compact_tabs_below;
    let compact_actions = content_w < COMPACT_ACTIONS_BELOW_W
        || (limited && content_w < compact_limited_below);
    let bar_gap = if narrow { TIGHT_GAP } else { HEADER_GAP };
    let min_crumb_w = if narrow {
        MIN_CRUMB_W_NARROW
    } else {
        MIN_CRUMB_W
    };
    let left_w = HIST_PILL_W
        + if sidebar_collapsed {
            SIDEBAR_OPEN_EXTRA_W
        } else {
            0.0
        };
    let tabs_w = if compact_tabs {
        TABS_COMPACT_W
    } else {
        tabs_full_w(lang)
    };
    let grouping_w = if compact_actions {
        GROUP_COMPACT_W
    } else {
        grouping_full_w(lang)
    };
    let limited_w = if limited {
        if compact_actions {
            LIMITED_ICON_W
        } else {
            limited_full_w(lang)
        }
    } else {
        0.0
    };
    let saver_label_w = saver_label_w(lang);
    let actions_w = |saver_w: f32| {
        saver_w
            + ACTIONS_TAIL_W
            + if limited {
                ACTIONS_EXTRA_GAP_W + limited_w
            } else {
                0.0
            }
    };
    let base_w = |saver_w: f32| {
        left_w
            + tabs_w
            + MENU_SEP_W
            + grouping_w
            + RIGHT_GROUP_GAP_W
            + actions_w(saver_w)
            + bar_gap * 4.0
    };
    let title_extra = TITLE_PILL_W + bar_gap;
    let mut show_saver_label = true;
    let mut show_title = false;
    let mut non_crumb_w = base_w(saver_label_w);
    if non_crumb_w + min_crumb_w > inner_w {
        show_saver_label = false;
        non_crumb_w = base_w(SAVER_ICON_W);
    }
    if non_crumb_w + title_extra + min_crumb_w <= inner_w {
        show_title = true;
        non_crumb_w += title_extra;
    }
    let crumb_budget = inner_w - non_crumb_w;
    let show_date_range =
        !narrow && has_date_range && crumb_budget >= MIN_CRUMB_WITH_RANGE;
    AppleHeaderLayout {
        narrow,
        compact_tabs,
        compact_actions,
        show_title,
        show_saver_label,
        show_date_range,
        bar_gap,
        crumb_budget,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn min_crumb(layout: &AppleHeaderLayout) -> f32 {
        if layout.narrow {
            MIN_CRUMB_W_NARROW
        } else {
            MIN_CRUMB_W
        }
    }

    #[test]
    fn responsive_plan_never_overlaps_buttons_across_common_widths() {
        for lang in [Lang::ZhCn, Lang::En] {
            for &w in &[
                1360.0, 1280.0, 1136.0, 1040.0, 900.0, 828.0, 816.0, 760.0, 700.0, 640.0,
                512.0, 400.0,
            ] {
                for &collapsed in &[false, true] {
                    // 收起侧栏时窗口最小宽度仍为 1040，内容区不会出现 400 这类极窄值。
                    if collapsed && w < 1040.0 {
                        continue;
                    }
                    let (left_pad, right_pad) = if collapsed {
                        (crate::MAC_TRAFFIC_LIGHT_SAFE_W, 16.0)
                    } else {
                        (16.0, 16.0)
                    };
                    for &limited in &[false, true] {
                        // 512px 以下仅存在极端拖宽侧栏 + 信息栏的理论组合；Limited 组合
                        // 从 512px 起纳入零溢出与最小面包屑断言。
                        if limited && w < 512.0 {
                            continue;
                        }
                        let layout = plan_apple_header(
                            w, left_pad, right_pad, limited, false, collapsed, lang,
                        );
                        assert!(
                            layout.crumb_budget >= 0.0,
                            "w={w} lang={lang:?} limited={limited} collapsed={collapsed} 顶栏按钮宽度超出可用区域：{layout:?}"
                        );
                        if layout.show_title {
                            assert!(
                                layout.crumb_budget >= MIN_CRUMB_W,
                                "w={w} lang={lang:?} limited={limited} collapsed={collapsed} 显示标题时必须保留常规面包屑最小宽度：{layout:?}"
                            );
                        }
                        if w >= 512.0 {
                            assert!(
                                layout.crumb_budget >= min_crumb(&layout),
                                "w={w} lang={lang:?} limited={limited} collapsed={collapsed} 面包屑低于最小余量：{layout:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn limited_management_buttons_also_fit_narrower_widths() {
        for lang in [Lang::ZhCn, Lang::En] {
            for &w in &[1040.0, 900.0, 828.0, 816.0, 760.0, 640.0, 512.0] {
                let layout = plan_apple_header(w, 16.0, 16.0, true, false, false, lang);
                assert!(
                    layout.crumb_budget >= 0.0,
                    "w={w} lang={lang:?} Limited 顶栏按钮宽度超出可用区域：{layout:?}"
                );
                if layout.show_title {
                    assert!(layout.crumb_budget >= MIN_CRUMB_W);
                }
                if w >= 512.0 {
                    assert!(
                        layout.crumb_budget >= min_crumb(&layout),
                        "w={w} lang={lang:?} Limited 面包屑低于最小余量：{layout:?}"
                    );
                }
            }
        }
        // 512px Limited：全部控件折叠为图标后仍保留窄窗最小面包屑余量。
        for lang in [Lang::ZhCn, Lang::En] {
            let tight = plan_apple_header(512.0, 16.0, 16.0, true, false, false, lang);
            assert!(tight.narrow && tight.compact_tabs && tight.compact_actions);
            assert!(!tight.show_title && !tight.show_saver_label);
            assert!(
                tight.crumb_budget >= MIN_CRUMB_W_NARROW,
                "512px Limited 必须保留窄窗最小面包屑余量：{tight:?}"
            );
        }
    }

    #[test]
    fn common_widths_keep_title_and_collapse_secondary_items_first() {
        // 默认 1360 窗口（侧栏展开、信息栏收起）content_w≈1136：保留标题与完整按钮。
        let wide = plan_apple_header(1136.0, 16.0, 16.0, false, false, false, Lang::ZhCn);
        assert!(!wide.narrow && !wide.compact_tabs && !wide.compact_actions);
        assert!(wide.show_title && wide.show_saver_label);

        // 默认 1360 窗口打开信息栏（content_w≈828）：标签/右侧按钮先折叠为图标态，
        // 标题仍保留且面包屑有足够空间，不与右侧按钮相撞。
        let open_inspector =
            plan_apple_header(828.0, 16.0, 16.0, false, false, false, Lang::ZhCn);
        assert!(open_inspector.compact_tabs && open_inspector.compact_actions);
        assert!(!open_inspector.narrow);
        assert!(open_inspector.show_title);
        assert!(open_inspector.crumb_budget >= MIN_CRUMB_W);

        // 较窄内容区：先隐藏标题，再折叠省流量文案，只保留图标按钮。
        let narrow = plan_apple_header(640.0, 16.0, 16.0, false, false, false, Lang::ZhCn);
        assert!(narrow.narrow && narrow.compact_tabs && narrow.compact_actions);
        assert!(!narrow.show_title && narrow.show_saver_label);
        assert!(narrow.crumb_budget >= MIN_CRUMB_W);

        let tight = plan_apple_header(512.0, 16.0, 16.0, false, false, false, Lang::ZhCn);
        assert!(!tight.show_title && !tight.show_saver_label);
        assert!(tight.crumb_budget >= MIN_CRUMB_W);

        // 日期范围仅在面包屑余量足够时出现，绝不挤出按钮。
        let with_range =
            plan_apple_header(1136.0, 16.0, 16.0, false, true, false, Lang::ZhCn);
        assert!(with_range.show_title);
        assert_eq!(
            with_range.show_date_range,
            with_range.crumb_budget >= MIN_CRUMB_WITH_RANGE
        );
        let narrow_range =
            plan_apple_header(640.0, 16.0, 16.0, false, true, false, Lang::ZhCn);
        assert!(!narrow_range.show_date_range);
    }

    #[test]
    fn date_range_positive_and_english_budget_keep_crumb_room() {
        // 真正展示日期范围的正例：1280 / 1360 宽窗中英文都有足够余量。
        for lang in [Lang::ZhCn, Lang::En] {
            for &w in &[1280.0, 1360.0] {
                let layout = plan_apple_header(w, 16.0, 16.0, false, true, false, lang);
                assert!(layout.show_title, "w={w} lang={lang:?} 应保留标题：{layout:?}");
                assert!(
                    layout.show_date_range,
                    "w={w} lang={lang:?} 应真正显示日期范围：{layout:?}"
                );
                assert!(layout.crumb_budget >= MIN_CRUMB_WITH_RANGE);
            }
            // 窄窗与中等宽度：英文文案按更宽预算折叠后，面包屑余量仍达标。
            let narrow = plan_apple_header(640.0, 16.0, 16.0, false, false, false, lang);
            assert!(narrow.narrow && narrow.crumb_budget >= MIN_CRUMB_W, "{narrow:?}");
            let mid = plan_apple_header(900.0, 16.0, 16.0, false, false, false, lang);
            assert!(mid.crumb_budget >= MIN_CRUMB_W, "w=900 lang={lang:?} {mid:?}");
            let wide = plan_apple_header(1136.0, 16.0, 16.0, false, false, false, lang);
            assert!(wide.crumb_budget >= MIN_CRUMB_W, "w=1136 lang={lang:?} {wide:?}");
        }
        // 英文标签更宽：各组件预算必须大于中文，且 1136 宽的面包屑余量相应更小。
        assert!(tabs_full_w(Lang::En) > tabs_full_w(Lang::ZhCn));
        assert!(grouping_full_w(Lang::En) > grouping_full_w(Lang::ZhCn));
        assert!(limited_full_w(Lang::En) > limited_full_w(Lang::ZhCn));
        assert!(saver_label_w(Lang::En) > saver_label_w(Lang::ZhCn));
        let zh = plan_apple_header(1136.0, 16.0, 16.0, false, false, false, Lang::ZhCn);
        let en = plan_apple_header(1136.0, 16.0, 16.0, false, false, false, Lang::En);
        assert!(
            en.crumb_budget < zh.crumb_budget,
            "英文预算必须计入更宽文案：zh={zh:?} en={en:?}"
        );
        // 英文 Limited 在 940/1136 等宽度自动保持图标态，避免长文案挤压面包屑。
        for &(w, collapsed) in &[(940.0, false), (1136.0, false), (1136.0, true)] {
            let layout = plan_apple_header(
                w,
                16.0,
                16.0,
                true,
                false,
                collapsed,
                Lang::En,
            );
            assert!(
                layout.crumb_budget >= MIN_CRUMB_W,
                "w={w} collapsed={collapsed} 英文 Limited 面包屑余量不足：{layout:?}"
            );
        }
    }

}

#[cfg(test)]
#[path = "../../../tests/unit/apple_header_tabs_tests.rs"]
mod tabs_tests;
