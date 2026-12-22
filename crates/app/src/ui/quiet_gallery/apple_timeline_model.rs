//! iCloud 照片时间线纯模型：日期分组、组合筛选、等高行与瀑布流列排布。
//!
//! 同时保留按需调用的旧分组函数（用于定向基准与兼容单测）；界面渲染走缓存存储。

use std::collections::{BTreeMap, HashSet};

use fullfold_core::quiet_gallery::QuietImage;

/// 旧分页步长（仅历史测试/基准引用；虚拟时间线不再按 400 截断）。
pub(crate) const APPLE_TIMELINE_PAGE_SIZE: usize = 400;

/// iCloud 照片排列方式（对照日期第三版稿：等高 · 原比例 / 瀑布流 / 方格）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AppleLayoutMode {
    Justified,
    Masonry,
    #[default]
    Square,
}

impl AppleLayoutMode {
    pub(crate) const ALL: [Self; 3] = [Self::Justified, Self::Masonry, Self::Square];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Justified => crate::i18n::t("等高 · 原比例"),
            Self::Masonry => crate::i18n::t("瀑布流"),
            Self::Square => crate::i18n::t("方格"),
        }
    }

    pub(crate) fn next(self) -> Self {
        match self {
            Self::Justified => Self::Masonry,
            Self::Masonry => Self::Square,
            Self::Square => Self::Justified,
        }
    }
}

/// iCloud 照片轻量媒体类型筛选（全部 / 视频 / 截屏）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AppleMediaFilter {
    #[default]
    All,
    Videos,
    Screenshots,
}

impl AppleMediaFilter {
    pub(crate) fn matches(self, img: &QuietImage) -> bool {
        match self {
            Self::All => true,
            Self::Videos => img.is_video,
            Self::Screenshots => img.is_screenshot,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AppleDateMode {
    Year,
    Month,
    #[default]
    Day,
    Continuous,
}

impl AppleDateMode {
    pub(crate) const ALL: [Self; 4] = [Self::Year, Self::Month, Self::Day, Self::Continuous];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Year => crate::i18n::t("按年"),
            Self::Month => crate::i18n::t("按月"),
            Self::Day => crate::i18n::t("按日"),
            Self::Continuous => crate::i18n::t("连续"),
        }
    }

    pub(crate) fn index(self) -> u8 {
        match self {
            Self::Year => 0,
            Self::Month => 1,
            Self::Day => 2,
            Self::Continuous => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum AppleDateKey {
    Known(i32, u32, u32),
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppleDateGroup {
    pub(crate) key: AppleDateKey,
    pub(crate) indices: Vec<usize>,
}

/// Howard Hinnant `civil_from_days`：将 Unix 毫秒转为 UTC `(year, month, day)`；
/// `ms <= 0` 视为未知日期返回 `None`。
pub(crate) fn utc_ymd_from_ms(ms: i64) -> Option<(i32, u32, u32)> {
    if ms <= 0 {
        return None;
    }
    let z = ms.div_euclid(86_400_000) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    Some((year, m as u32, d as u32))
}

/// 按日期粒度将条目下标倒序分组（未知日期排在最后）。
pub(crate) fn group_apple_indices(
    images: &[QuietImage],
    mode: AppleDateMode,
    scope_year: Option<i32>,
    scope_month: Option<(i32, u32)>,
) -> Vec<AppleDateGroup> {
    group_apple_indices_in_range(images, mode, scope_year, scope_month, None, None)
}

/// 按日期粒度与可选起止日期（含边界）将条目下标倒序分组。
///
/// 未过滤的旧路径保留为 `pub(crate)` 供基准对比；界面时间线改用
/// [`super::apple_timeline_store::AppleTimelineStore`] 缓存结果，不再每帧调用。
pub(crate) fn group_apple_indices_in_range(
    images: &[QuietImage],
    mode: AppleDateMode,
    scope_year: Option<i32>,
    scope_month: Option<(i32, u32)>,
    date_from: Option<(i32, u32, u32)>,
    date_to: Option<(i32, u32, u32)>,
) -> Vec<AppleDateGroup> {
    let mut known: BTreeMap<(i32, u32, u32), Vec<usize>> = BTreeMap::new();
    let mut unknown: Vec<usize> = Vec::new();
    let has_filter =
        scope_year.is_some() || scope_month.is_some() || date_from.is_some() || date_to.is_some();
    for (ix, img) in images.iter().enumerate() {
        let Some((y, m, d)) = utc_ymd_from_ms(img.mtime) else {
            if !has_filter {
                unknown.push(ix);
            }
            continue;
        };
        if let Some((sy, sm)) = scope_month {
            if y != sy || m != sm {
                continue;
            }
        } else if let Some(sy) = scope_year
            && y != sy
        {
            continue;
        }
        if date_from.is_some_and(|f| (y, m, d) < f) || date_to.is_some_and(|t| (y, m, d) > t) {
            continue;
        }
        let k = match mode {
            AppleDateMode::Year => (y, 0, 0),
            AppleDateMode::Month => (y, m, 0),
            AppleDateMode::Day | AppleDateMode::Continuous => (y, m, d),
        };
        known.entry(k).or_default().push(ix);
    }
    let mut out: Vec<AppleDateGroup> = known
        .into_iter()
        .rev()
        .map(|((y, m, d), indices)| AppleDateGroup {
            key: AppleDateKey::Known(y, m, d),
            indices,
        })
        .collect();
    if !unknown.is_empty() {
        out.push(AppleDateGroup {
            key: AppleDateKey::Unknown,
            indices: unknown,
        });
    }
    out
}

/// 返回所有含已知日期的 `(年, 月, 数量)` 列表（按年月倒序），供快捷日期跳转条使用。
pub(crate) fn available_apple_year_months(images: &[QuietImage]) -> Vec<(i32, u32, usize)> {
    let mut counts: BTreeMap<(i32, u32), usize> = BTreeMap::new();
    for img in images {
        if let Some((y, m, _)) = utc_ymd_from_ms(img.mtime) {
            *counts.entry((y, m)).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .rev()
        .map(|((y, m), n)| (y, m, n))
        .collect()
}

/// 格式化当前视图覆盖的日期范围（例如 `2024年2月 – 2026年12月`、`2026年12月`）。
pub(crate) fn format_apple_date_range(
    images: &[QuietImage],
    scope_year: Option<i32>,
    scope_month: Option<(i32, u32)>,
) -> Option<String> {
    if let Some((y, m)) = scope_month {
        return Some(format!("{y}年{m}月"));
    }
    let yms: Vec<(i32, u32)> = available_apple_year_months(images)
        .into_iter()
        .filter(|(y, _, _)| scope_year.is_none_or(|sy| sy == *y))
        .map(|(y, m, _)| (y, m))
        .collect();
    let newest = *yms.first()?;
    let oldest = *yms.last()?;
    if newest == oldest {
        Some(format!("{}年{}月", newest.0, newest.1))
    } else if newest.0 == oldest.0 {
        Some(format!("{}年{}月 – {}月", oldest.0, oldest.1, newest.1))
    } else {
        Some(format!(
            "{}年{}月 – {}年{}月",
            oldest.0, oldest.1, newest.0, newest.1
        ))
    }
}

/// 归一化宽高比：仅对非有限值、零值或负值回退 `1.0`，不做 `0.4–3.0` 截断以保留极端长图与全景原比。
pub(crate) fn sanitize_aspect(raw: f32) -> f32 {
    if raw.is_finite() && raw > 0.0 {
        raw
    } else {
        1.0
    }
}

/// 等高 · 原比例行排布：保留全图原比（不截断 0.4–3.0、不强行拉宽窄图），
/// 兼顾极端长图（1:10）、全景（10:1）、单图行、窄窗与混排行，总宽绝不超过 `avail_w`。
/// 返回每行的 `(组内局部下标, 宽, 高)`。
pub(crate) fn build_justified_rows(
    aspects: &[f32],
    avail_w: f32,
    target_h: f32,
    gap: f32,
) -> Vec<Vec<(usize, f32, f32)>> {
    if aspects.is_empty() || !avail_w.is_finite() || avail_w <= 40.0 {
        return Vec::new();
    }
    let target_h = if target_h.is_finite() && target_h > 0.0 {
        target_h
    } else {
        160.0
    };
    let gap = if gap.is_finite() && gap >= 0.0 {
        gap
    } else {
        0.0
    };
    let max_h = (target_h * 1.38).min(8192.0);
    let mut rows = Vec::new();
    let mut start = 0usize;
    let n = aspects.len();
    while start < n {
        let mut sum_r = 0.0_f32;
        let mut end = start;
        while end < n {
            let r = sanitize_aspect(aspects[end]);
            let next_sum = sum_r + r;
            let count = (end - start + 1) as f32;
            let w_at_target = next_sum * target_h + gap * (count - 1.0);
            sum_r = next_sum;
            end += 1;
            if w_at_target >= avail_w * 0.92 || end == n {
                break;
            }
        }
        let count = (end - start) as f32;
        let inner_w = (avail_w - gap * (count - 1.0)).max(1.0);
        let raw_h = inner_w / sum_r;
        let row_h = if end == n && raw_h > target_h * 1.28 {
            target_h.clamp(1.0, 8192.0).round()
        } else if raw_h > max_h {
            max_h.clamp(1.0, 8192.0).floor()
        } else {
            raw_h.clamp(1.0, 8192.0).floor()
        }
        .max(1.0);
        let mut row = Vec::with_capacity(end - start);
        let mut used_w = 0.0_f32;
        for (offset, &raw_r) in aspects[start..end].iter().enumerate() {
            let r = sanitize_aspect(raw_r);
            let rem = (inner_w - used_w - (end - start - 1 - offset) as f32).max(1.0);
            let w = (r * row_h).round().clamp(1.0, rem);
            used_w += w;
            row.push((start + offset, w, row_h));
        }
        rows.push(row);
        start = end;
    }
    rows
}

/// 最短列优先的原比例瀑布流排布：保留极端长图与全景真实比例（不做 0.4–3.0 裁切），
/// 仅对非有限值/零值/负值回退 1.0，并将单卡高度限制在 GPU 安全范围 `[1.0, 8192.0]`。
pub(crate) fn build_masonry_columns(
    aspects: &[f32],
    cols: usize,
    col_w: f32,
    gap: f32,
) -> Vec<Vec<(usize, f32)>> {
    let cols = cols.max(1);
    let col_w = col_w.max(1.0);
    // 列归属与主图库/Quiet 共用规范化参考列宽，同列数缩放下不因像素取整翻转。
    let assigned = crate::masonry::assign_waterfall_columns(
        aspects,
        cols,
        crate::masonry::WATERFALL_REF_W,
        gap,
        1.0,
        8192.0,
    );
    let mut columns: Vec<Vec<(usize, f32)>> = vec![Vec::new(); cols];
    for (ix, (&raw_r, &best)) in aspects.iter().zip(&assigned).enumerate() {
        let r = sanitize_aspect(raw_r);
        let h = (col_w / r).round().clamp(1.0, 8192.0);
        columns[best].push((ix, h));
    }
    columns
}

/// 纯函数：判断单张 iCloud 照片是否通过当前组合筛选（媒体类型、隐藏截屏、相簿、最近添加、已导入）。
pub(crate) fn apple_image_matches_filters(
    img: &QuietImage,
    media_filter: AppleMediaFilter,
    hide_screenshots: bool,
    album_asset_ids: Option<&HashSet<&str>>,
    recently_added_ids: Option<&HashSet<&str>>,
    imported_only: bool,
    imported_ids: &HashSet<String>,
) -> bool {
    if hide_screenshots && img.is_screenshot {
        return false;
    }
    if !media_filter.matches(img) {
        return false;
    }
    if let Some(allowed) = album_asset_ids
        && !allowed.contains(img.source_id.as_str())
    {
        return false;
    }
    if let Some(recent) = recently_added_ids
        && !recent.contains(img.source_id.as_str())
    {
        return false;
    }
    if imported_only && !imported_ids.contains(img.source_id.as_str()) {
        return false;
    }
    true
}

/// 按筛选条件一次性分组（缓存存储的唯一构建入口；未知日期仅在未设日期范围时保留）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn group_apple_indices_filtered(
    images: &[QuietImage],
    mode: AppleDateMode,
    scope_year: Option<i32>,
    scope_month: Option<(i32, u32)>,
    date_from: Option<(i32, u32, u32)>,
    date_to: Option<(i32, u32, u32)>,
    media_filter: AppleMediaFilter,
    hide_screenshots: bool,
    album_ids: Option<&[String]>,
    recently_added_ids: Option<&[String]>,
    imported_only: bool,
    imported_ids: &HashSet<String>,
) -> (Vec<AppleDateGroup>, Option<i32>, usize) {
    let album_set: Option<HashSet<&str>> =
        album_ids.map(|ids| ids.iter().map(String::as_str).collect());
    let recent_set: Option<HashSet<&str>> =
        recently_added_ids.map(|ids| ids.iter().map(String::as_str).collect());
    let has_date_filter =
        scope_year.is_some() || scope_month.is_some() || date_from.is_some() || date_to.is_some();
    let apply_extra = media_filter != AppleMediaFilter::All
        || hide_screenshots
        || album_set.is_some()
        || recent_set.is_some()
        || imported_only;
    let mut known: BTreeMap<(i32, u32, u32), Vec<usize>> = BTreeMap::new();
    let mut unknown: Vec<usize> = Vec::new();
    for (ix, img) in images.iter().enumerate() {
        let ymd = utc_ymd_from_ms(img.mtime);
        if ymd.is_none() && has_date_filter {
            continue;
        }
        if let Some((y, m, d)) = ymd {
            if let Some((sy, sm)) = scope_month {
                if y != sy || m != sm {
                    continue;
                }
            } else if let Some(sy) = scope_year
                && y != sy
            {
                continue;
            }
            if date_from.is_some_and(|f| (y, m, d) < f) || date_to.is_some_and(|t| (y, m, d) > t) {
                continue;
            }
        }
        if apply_extra
            && !apple_image_matches_filters(
                img,
                media_filter,
                hide_screenshots,
                album_set.as_ref(),
                recent_set.as_ref(),
                imported_only,
                imported_ids,
            )
        {
            continue;
        }
        match ymd {
            Some((y, m, d)) => {
                let k = match mode {
                    AppleDateMode::Year => (y, 0, 0),
                    AppleDateMode::Month => (y, m, 0),
                    AppleDateMode::Day | AppleDateMode::Continuous => (y, m, d),
                };
                known.entry(k).or_default().push(ix);
            }
            None => unknown.push(ix),
        }
    }
    let mut out: Vec<AppleDateGroup> = known
        .into_iter()
        .rev()
        .map(|((y, m, d), indices)| AppleDateGroup {
            key: AppleDateKey::Known(y, m, d),
            indices,
        })
        .collect();
    if !unknown.is_empty() {
        out.push(AppleDateGroup {
            key: AppleDateKey::Unknown,
            indices: unknown,
        });
    }
    let latest_year = out.iter().find_map(|g| match g.key {
        AppleDateKey::Known(y, _, _) => Some(y),
        AppleDateKey::Unknown => None,
    });
    let total: usize = out.iter().map(|g| g.indices.len()).sum();
    (out, latest_year, total)
}
