//! iCloud 照片时间线缓存存储：按数据集/筛选键缓存分组，按布局参数缓存虚拟行模型。
//!
//! 渲染、滚动、省流量切换与自动补图只读缓存；只有键真正变化时才重建一次。

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use fullfold_core::quiet_gallery::QuietImage;

use super::layout::{
    AppleLayoutParams, AppleScrollAnchor, AppleTimelineLayout, AppleTimelineLayoutKey,
    build_apple_timeline_layout,
};
use super::model::*;

/// 右侧年月导航项：当前筛选分组中的月份、项数与首卡平铺下标（只缓存一次）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppleRailMonth {
    pub(crate) year: i32,
    pub(crate) month: u32,
    pub(crate) count: usize,
    pub(crate) first_flat_ix: usize,
}

/// 分组缓存键：数据集身份 + 所有影响筛选结果的条件与底层集合版本。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppleTimelineFilterKey {
    pub(crate) flat_ptr: usize,
    pub(crate) flat_len: usize,
    pub(crate) view_favorites: bool,
    pub(crate) date_mode: AppleDateMode,
    pub(crate) scope_year: Option<i32>,
    pub(crate) scope_month: Option<(i32, u32)>,
    pub(crate) date_from: Option<(i32, u32, u32)>,
    pub(crate) date_to: Option<(i32, u32, u32)>,
    pub(crate) media_filter: AppleMediaFilter,
    pub(crate) hide_screenshots: bool,
    pub(crate) recently_added_only: bool,
    pub(crate) imported_only: bool,
    pub(crate) selected_album_id: Option<String>,
    pub(crate) albums_revision: u64,
    pub(crate) imported_revision: u64,
}

#[derive(Default)]
pub(crate) struct AppleTimelineStore {
    /// 持有最近一次分组使用到的清单指针，确保地址不会被新清单复用而误命中缓存。
    data_flat: Option<Rc<Vec<QuietImage>>>,
    filter_key: Option<AppleTimelineFilterKey>,
    groups: Rc<Vec<AppleDateGroup>>,
    year_months: Rc<Vec<(i32, u32, usize)>>,
    rail_months: Rc<Vec<AppleRailMonth>>,
    latest_year: Option<i32>,
    total_matching: usize,
    groups_revision: u64,
    /// 真实分组重建次数（测试与指标用）。
    pub(crate) group_builds: u64,
    layout_key: Option<AppleTimelineLayoutKey>,
    layout: Option<Rc<AppleTimelineLayout>>,
    /// 真实布局重建次数（测试与指标用）。
    pub(crate) layout_builds: u64,
    pub(crate) last_anchor: Option<AppleScrollAnchor>,
    /// 显式的下一次滚动目标（日期跳转 / 封面钻取），即使布局键未变也要执行。
    pub(crate) scroll_target: Option<AppleScrollAnchor>,
}

impl AppleTimelineStore {
    pub(crate) fn filter_key(&self) -> Option<&AppleTimelineFilterKey> {
        self.filter_key.as_ref()
    }

    pub(crate) fn groups(&self) -> Rc<Vec<AppleDateGroup>> {
        Rc::clone(&self.groups)
    }

    pub(crate) fn year_months(&self) -> Rc<Vec<(i32, u32, usize)>> {
        Rc::clone(&self.year_months)
    }

    pub(crate) fn rail_months(&self) -> Rc<Vec<AppleRailMonth>> {
        Rc::clone(&self.rail_months)
    }

    pub(crate) fn latest_year(&self) -> Option<i32> {
        self.latest_year
    }

    pub(crate) fn total_matching(&self) -> usize {
        self.total_matching
    }

    pub(crate) fn layout(&self) -> Option<Rc<AppleTimelineLayout>> {
        self.layout.clone()
    }

    pub(crate) fn has_layout(&self) -> bool {
        self.layout.is_some()
    }

    pub(crate) fn groups_revision(&self) -> u64 {
        self.groups_revision
    }

    /// 确保分组缓存与当前筛选键一致；键相同直接复用（O(1)）。
    pub(crate) fn ensure_groups(
        &mut self,
        flat: &Rc<Vec<QuietImage>>,
        key: AppleTimelineFilterKey,
        album_ids: Option<&[String]>,
        recent_ids: Option<&[String]>,
        imported_ids: &HashSet<String>,
    ) -> Rc<Vec<AppleDateGroup>> {
        let same_flat = self
            .data_flat
            .as_ref()
            .is_some_and(|held| Rc::ptr_eq(held, flat));
        if same_flat && self.filter_key.as_ref() == Some(&key) {
            return Rc::clone(&self.groups);
        }
        self.group_builds = self.group_builds.wrapping_add(1);
        self.groups_revision = self.groups_revision.wrapping_add(1);
        let (groups, latest_year, total_matching) = group_apple_indices_filtered(
            flat.as_slice(),
            key.date_mode,
            key.scope_year,
            key.scope_month,
            key.date_from,
            key.date_to,
            key.media_filter,
            key.hide_screenshots,
            album_ids,
            recent_ids,
            key.imported_only,
            imported_ids,
        );
        let mut rail_map: BTreeMap<(i32, u32), (usize, usize)> = BTreeMap::new();
        for group in &groups {
            if let AppleDateKey::Known(y, m, _) = group.key
                && let Some(&first) = group.indices.first()
            {
                let entry = rail_map.entry((y, m)).or_insert((0, first));
                entry.0 = entry.0.saturating_add(group.indices.len());
            }
        }
        self.rail_months = Rc::new(
            rail_map
                .into_iter()
                .rev()
                .map(|((year, month), (count, first_flat_ix))| AppleRailMonth {
                    year,
                    month,
                    count,
                    first_flat_ix,
                })
                .collect(),
        );
        self.groups = Rc::new(groups);
        self.year_months = Rc::new(available_apple_year_months(flat.as_slice()));
        self.latest_year = latest_year;
        self.total_matching = total_matching;
        self.data_flat = Some(Rc::clone(flat));
        self.filter_key = Some(key);
        self.layout = None;
        self.layout_key = None;
        self.last_anchor = None;
        Rc::clone(&self.groups)
    }

    /// 确保虚拟行模型与当前分组/布局参数一致；键相同直接复用。
    pub(crate) fn ensure_layout(
        &mut self,
        flat: &[QuietImage],
        params: &AppleLayoutParams,
    ) -> Rc<AppleTimelineLayout> {
        let key = params.key(self.groups_revision);
        if self.layout_key.as_ref() == Some(&key)
            && let Some(layout) = &self.layout
        {
            return Rc::clone(layout);
        }
        self.layout_builds = self.layout_builds.wrapping_add(1);
        let layout = Rc::new(build_apple_timeline_layout(
            self.groups.as_slice(),
            flat,
            params,
        ));
        self.layout_key = Some(key);
        self.layout = Some(Rc::clone(&layout));
        self.last_anchor = None;
        layout
    }

    pub(crate) fn set_anchor(&mut self, anchor: Option<AppleScrollAnchor>) {
        self.last_anchor = anchor;
    }

    pub(crate) fn request_scroll_target(&mut self, anchor: Option<AppleScrollAnchor>) {
        self.scroll_target = anchor;
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/apple_timeline_model_tests.rs"]
mod tests;
