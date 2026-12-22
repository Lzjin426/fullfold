//! iCloud 照片日期选择器纯模型：4×3 月份网格、年份步进、方向键几何、快捷预设与日期算术。
//!
//! 不依赖 GPUI 与窗口状态，全部可在 Windows / Wasm 单测。

use crate::i18n::Lang;

pub(crate) type Ymd = (i32, u32, u32);

/// 月份网格固定四列；月份视图为 4×3 十二格，年份视图按同样列宽向下延伸。
pub(crate) const GRID_COLS: usize = 4;
pub(crate) const GRID_ROWS: usize = 3;
pub(crate) const MONTHS: u32 = 12;

const _: () = assert!(GRID_COLS * GRID_ROWS == MONTHS as usize);

/// 4×3 月份网格中的单个单元格状态（按真实 UTC 年月聚合）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PickerMonth {
    pub(crate) month: u32,
    pub(crate) count: usize,
    pub(crate) has_assets: bool,
    pub(crate) selected: bool,
}

/// 有素材的年份（降序去重），供年份步进与年份视图共用。
pub(crate) fn available_years(year_months: &[(i32, u32, usize)]) -> Vec<i32> {
    let mut years: Vec<i32> = year_months.iter().map(|&(y, _, _)| y).collect();
    years.sort_unstable_by(|a, b| b.cmp(a));
    years.dedup();
    years
}

/// 打开选择器时的默认浏览年份：已选月份 → 已钻取年份 → 当前视口锚点年份 → 最新素材年份 → 今年。
pub(crate) fn picker_initial_year(
    scope_month: Option<(i32, u32)>,
    scope_year: Option<i32>,
    anchor_year: Option<i32>,
    latest_year: Option<i32>,
    today_year: i32,
) -> i32 {
    scope_month
        .map(|(y, _)| y)
        .or(scope_year)
        .or(anchor_year)
        .or(latest_year)
        .unwrap_or(today_year)
}

/// 在降序年份列表中向前/向后步进。`older` 为 true 表示更早一年（左箭头）。
pub(crate) fn step_picker_year(years_desc: &[i32], current: i32, older: bool) -> Option<i32> {
    if years_desc.is_empty() {
        return None;
    }
    if let Some(ix) = years_desc.iter().position(|&y| y == current) {
        if older {
            years_desc.get(ix + 1).copied()
        } else if ix == 0 {
            None
        } else {
            Some(years_desc[ix - 1])
        }
    } else if older {
        years_desc.iter().copied().find(|&y| y < current)
    } else {
        years_desc.iter().rev().copied().find(|&y| y > current)
    }
}

/// 指定年份的 12 个月份单元格：有素材可点、当前选中高亮、无素材禁用。
pub(crate) fn month_grid(
    year: i32,
    year_months: &[(i32, u32, usize)],
    scope_month: Option<(i32, u32)>,
) -> [PickerMonth; 12] {
    std::array::from_fn(|i| {
        let month = i as u32 + 1;
        let count = year_months
            .iter()
            .find(|&&(y, m, _)| y == year && m == month)
            .map_or(0, |&(_, _, count)| count);
        PickerMonth {
            month,
            count,
            has_assets: count > 0,
            selected: scope_month == Some((year, month)),
        }
    })
}

/// 方向键移动。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GridMove {
    Left,
    Right,
    Up,
    Down,
}

impl GridMove {
    pub(crate) fn from_key(key: &str) -> Option<Self> {
        match key {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            _ => None,
        }
    }
}

/// 等宽网格方向键目标位置：越界返回 `None`（不环绕，避免跳行误解）。
pub(crate) fn grid_neighbor(
    index: usize,
    len: usize,
    cols: usize,
    mv: GridMove,
) -> Option<usize> {
    if cols == 0 || index >= len {
        return None;
    }
    let col = index % cols;
    match mv {
        GridMove::Left => (col > 0).then(|| index - 1),
        GridMove::Right => (col + 1 < cols && index + 1 < len).then(|| index + 1),
        GridMove::Up => (index >= cols).then(|| index - cols),
        GridMove::Down => (index + cols < len).then(|| index + cols),
    }
}

/// 前端快捷预设。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DatePreset {
    Last7Days,
    Last30Days,
    ThisYear,
}

impl DatePreset {
    pub(crate) const ALL: [Self; 3] = [Self::Last7Days, Self::Last30Days, Self::ThisYear];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Last7Days => "7",
            Self::Last30Days => "30",
            Self::ThisYear => "year",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Last7Days => crate::i18n::t("近 7 天"),
            Self::Last30Days => crate::i18n::t("近 30 天"),
            Self::ThisYear => crate::i18n::t("今年"),
        }
    }
}

fn days_from_civil((y, m, d): Ymd) -> i64 {
    let y = i64::from(y) - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = (u64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + u64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn civil_from_days(z: i64) -> Ymd {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y as i32, m as u32, d as u32)
}

/// 纯日期加减（UTC 民用历，跨月/闰年正确）。
pub(crate) fn add_days(ymd: Ymd, delta: i64) -> Ymd {
    civil_from_days(days_from_civil(ymd) + delta)
}

/// 预设区间（含首尾）：近 7 天 / 近 30 天 / 今年。
pub(crate) fn preset_range(preset: DatePreset, today: Ymd) -> (Ymd, Ymd) {
    match preset {
        DatePreset::Last7Days => (add_days(today, -6), today),
        DatePreset::Last30Days => (add_days(today, -29), today),
        DatePreset::ThisYear => ((today.0, 1, 1), (today.0, 12, 31)),
    }
}

/// 当前输入值正好命中哪个预设（单边或空值不算命中）。
pub(crate) fn active_preset(from: Option<Ymd>, to: Option<Ymd>, today: Ymd) -> Option<DatePreset> {
    let (from, to) = (from?, to?);
    DatePreset::ALL
        .into_iter()
        .find(|&preset| preset_range(preset, today) == (from, to))
}

/// 本地民用日期（快捷预设的「今天」）。
pub(crate) fn local_today_ymd() -> Ymd {
    use chrono::{Datelike, Local};
    let now = Local::now().date_naive();
    (now.year(), now.month(), now.day())
}

/// 是否全部日期（可复位态）：任何日期范围或 drill 范围生效时均非「全部日期」。
pub(crate) fn all_dates_selected(
    date_from: Option<Ymd>,
    date_to: Option<Ymd>,
    scope_year: Option<i32>,
    scope_month: Option<(i32, u32)>,
) -> bool {
    date_from.is_none() && date_to.is_none() && scope_year.is_none() && scope_month.is_none()
}

/// 月份网格短标签（中文「1月」，英文 Jan…Dec）。
pub(crate) fn picker_month_label_for(lang: Lang, month: u32) -> String {
    if lang == Lang::En {
        const EN_MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let ix = (month.saturating_sub(1) as usize).min(EN_MONTHS.len() - 1);
        EN_MONTHS[ix].to_string()
    } else {
        format!("{month}月")
    }
}

pub(crate) fn picker_month_label(month: u32) -> String {
    picker_month_label_for(crate::i18n::lang(), month)
}

#[cfg(test)]
#[path = "../../../tests/unit/apple_date_picker_tests.rs"]
mod tests;
