//! 搜索面板命中可见集合、批注/文件夹分组接线与返回搜索恢复。

use crate::api::{AnnotationHit, FolderHit, ItemSummary};

use super::model::{PanelGroupRows, PanelRowRef};
use super::*;

impl SearchPanel {
    /// 恢复返回搜索后的首次选中：优先稳定命中，找不到则用旧行号兜底；
    /// 外部异步查询在途时保留目标，供回包后再次按稳定身份校正选中行。
    pub(crate) fn begin_return_restore(&mut self) {
        let Some(state) = self.v3.return_restore.as_ref() else {
            return;
        };
        let hit = state.hit.clone();
        let flat = state.flat;
        if let Some(found) = self.return_hit_flat(&hit) {
            self.selected = found;
        } else {
            let rows = self.flat_rows();
            self.selected = if rows > 0 { flat.min(rows - 1) } else { 0 };
        }
        self.v3.scroll_selected_pending = true;
        if !self.external_pending {
            self.v3.return_restore = None;
        }
    }

    /// 外部回包重建标题命中后按稳定身份校正选中行；回包完成才释放待恢复目标。
    pub(crate) fn settle_return_restore(&mut self, complete: bool) {
        let Some(state) = self.v3.return_restore.as_ref() else {
            return;
        };
        let hit = state.hit.clone();
        if let Some(found) = self.return_hit_flat(&hit) {
            self.selected = found;
            self.v3.scroll_selected_pending = true;
        }
        if complete {
            self.v3.return_restore = None;
        }
    }

    fn return_hit_flat(&self, hit: &SearchReturnHit) -> Option<usize> {
        let mut flat = 0usize;
        for group in self.visible_group_slices() {
            for row in group.rows {
                match (row, hit) {
                    (PanelRowRef::Title(ix), SearchReturnHit::InternalId(id)) => {
                        let item = &self.title_hits[ix];
                        if item.origin.is_none() && &item.id == id {
                            return Some(flat);
                        }
                    }
                    (PanelRowRef::Title(ix), SearchReturnHit::ExternalOrigin(origin)) => {
                        if self.title_hits[ix].origin.as_ref() == Some(origin) {
                            return Some(flat);
                        }
                    }
                    (PanelRowRef::Body(ix), SearchReturnHit::Body { item_id, position }) => {
                        if &self.body_hits[ix].id == item_id && ix == *position {
                            return Some(flat);
                        }
                    }
                    (PanelRowRef::Annotation(ix), SearchReturnHit::Annotation { item_id, highlight_id }) => {
                        let Some(hit) = self.annotation_hits.get(ix) else { continue; };
                        if &hit.item_id == item_id && &hit.highlight_id == highlight_id {
                            return Some(flat);
                        }
                    }
                    (PanelRowRef::Folder(ix), SearchReturnHit::Folder(folder_id)) => {
                        let Some(folder) = self.folder_hits.get(ix) else { continue; };
                        if &folder.id == folder_id {
                            return Some(flat);
                        }
                    }
                    _ => {}
                }
                flat += 1;
            }
        }
        None
    }

}

impl SearchPanel {
    /// 空词浏览态：来源/类型/筛选/多选/范围任一激活时，空查询走全库真实匹配结果。
    pub fn has_browse_criteria(&self) -> bool {
        panel_browse_active(
            self.scope,
            self.type_tab,
            self.source_filter,
            self.v3.filters.is_active(),
            self.v3.multi_mode,
        )
    }

    /// 正文命中仅在内来源（全部/Fullfold）且无组合筛选时可见：
    /// 正文命中摘要是纯文本，没有站点/色板/评分等字段，不伪造匹配。
    pub fn visible_body_count(&self) -> usize {
        if self.source_filter.includes_internal_body() && !self.v3.filters.is_active() {
            self.body_hits.len()
        } else {
            0
        }
    }

    /// 批注/文件夹命中间内容也只在内部来源且无组合筛选时可见。
    fn internal_extras_visible(&self) -> bool {
        self.source_filter.includes_internal_body() && !self.v3.filters.is_active()
    }

    pub fn visible_annotation_count(&self) -> usize {
        if self.internal_extras_visible() {
            self.annotation_total.max(self.annotation_hits.len())
        } else {
            0
        }
    }

    pub fn visible_folder_count(&self) -> usize {
        if self.internal_extras_visible() {
            self.folder_total.max(self.folder_hits.len())
        } else {
            0
        }
    }

    fn visible_annotations(&self) -> &[AnnotationHit] {
        if self.internal_extras_visible() { &self.annotation_hits } else { &[] }
    }

    fn visible_folders(&self) -> &[FolderHit] {
        if self.internal_extras_visible() { &self.folder_hits } else { &[] }
    }

    pub fn type_counts(&self) -> [usize; 6] {
        count_panel_types(
            &self.title_hits,
            self.visible_body_count(),
            self.visible_annotation_count(),
            self.visible_folder_count(),
        )
    }

    /// 来源下拉菜单计数：按当前组合筛选过滤后的各来源命中数（正文/批注/文件夹仅内来源可见时计入）。
    pub fn source_counts(&self) -> [(PanelSourceFilter, usize); 6] {
        let extra = if !self.v3.filters.is_active() {
            self.annotation_total.max(self.annotation_hits.len())
                + self.folder_total.max(self.folder_hits.len())
        } else {
            0
        };
        let mut counts = if !self.v3.filters.is_active() {
            count_panel_sources(
                &self.internal_title_hits,
                &self.external_hits,
                self.visible_body_count(),
            )
        } else {
            let now = now_ms();
            let internal: Vec<ItemSummary> = self
                .internal_title_hits
                .iter()
                .filter(|item| self.v3.filters.matches_at(item, now))
                .cloned()
                .collect();
            let external: Vec<ItemSummary> = self
                .external_hits
                .iter()
                .filter(|item| self.v3.filters.matches_at(item, now))
                .cloned()
                .collect();
            count_panel_sources(&internal, &external, self.visible_body_count())
        };
        if extra > 0 {
            counts[0].1 += extra;
            counts[1].1 += extra;
        }
        counts
    }

    pub fn visible_group_slices(&self) -> Vec<PanelGroupRows> {
        // 空词最近搜索态只在筛选浮层打开时预取真实全库计数，结果行不进入可见列表/键盘导航。
        if self.text.trim().is_empty() && !self.has_browse_criteria() {
            return Vec::new();
        }
        let annotations = self.visible_annotations();
        let folders = self.visible_folders();
        plan_panel_groups(
            self.type_tab,
            &self.title_hits,
            self.visible_body_count(),
            annotations,
            self.visible_annotation_count(),
            folders,
            self.visible_folder_count(),
        )
    }

    /// 清空已加载命中（空词筛选浮层关闭且无浏览条件时回到纯最近搜索态）。
    pub(crate) fn clear_loaded_results(&mut self) {
        self.title_hits.clear();
        self.title_total = 0;
        self.internal_title_hits.clear();
        self.internal_title_total = 0;
        self.external_hits.clear();
        self.external_total = 0;
        self.external_pending = false;
        self.external_error = None;
        self.external_generation = self.external_generation.wrapping_add(1);
        self.offline_repos.clear();
        self.failed_repos.clear();
        self.body_hits.clear();
        self.body_total = 0;
        self.annotation_hits.clear();
        self.annotation_total = 0;
        self.folder_hits.clear();
        self.folder_total = 0;
        self.selected = 0;
        self.v3.checked_ids.clear();
        self.v3.return_restore = None;
        self.v3.results_scroll.set_offset(point(px(0.), px(0.)));
        self.v3.scroll_selected_pending = false;
    }

    /// 查询条件变化后回到列表顶部，并取消旧的返回定位请求。
    pub(crate) fn reset_results_scroll(&mut self) {
        self.v3.results_scroll.set_offset(point(px(0.), px(0.)));
        self.v3.scroll_selected_pending = false;
    }

    /// 当前可见行数（分组、上限与类型标签统一在 `visible_group_slices`）。
    pub fn flat_rows(&self) -> usize {
        self.visible_group_slices()
            .iter()
            .map(|g| g.rows.len())
            .sum()
    }

    /// 平铺下标 → 命中（与屏幕上的分组顺序严格一致）。
    pub fn hit_at(&self, flat: usize) -> Option<PanelHit<'_>> {
        let mut cur = 0usize;
        for group in self.visible_group_slices() {
            if flat < cur + group.rows.len() {
                return match group.rows[flat - cur] {
                    PanelRowRef::Title(ix) => self.title_hits.get(ix).map(PanelHit::Title),
                    PanelRowRef::Body(ix) => self.body_hits.get(ix).map(PanelHit::Body),
                    PanelRowRef::Annotation(ix) => self.annotation_hits.get(ix).map(PanelHit::Annotation),
                    PanelRowRef::Folder(ix) => self.folder_hits.get(ix).map(PanelHit::Folder),
                };
            }
            cur += group.rows.len();
        }
        None
    }

    /// 重新合并内部命中与外部图片命中，按当前来源 + 组合筛选，并清理已不可见的勾选。
    pub(crate) fn rebuild_title_hits(&mut self) {
        let merged = merge_panel_title_hits(&self.internal_title_hits, &self.external_hits);
        let mut hits = filter_panel_title_hits(&merged, self.source_filter);
        if self.v3.filters.is_active() {
            let now = now_ms();
            hits.retain(|item| self.v3.filters.matches_at(item, now));
        }
        self.title_hits = hits;
        self.title_total = self.internal_title_total.saturating_add(self.external_total);
        let visible_ids: Vec<&str> = self.title_hits.iter().map(|i| i.id.as_str()).collect();
        self.v3
            .checked_ids
            .retain(|id| visible_ids.iter().any(|v| *v == id));
        if self.selected >= self.flat_rows() {
            self.selected = self.flat_rows().saturating_sub(1);
        }
    }
}

/// 多选勾选切换（左键点击与键盘 Enter 共用同一入口）；返回切换后是否选中。
pub fn toggle_checked_id(checked: &mut Vec<String>, id: &str) -> bool {
    if let Some(pos) = checked.iter().position(|x| x == id) {
        checked.remove(pos);
        false
    } else {
        checked.push(id.to_string());
        true
    }
}

/// 返回搜索时让选中行可见所需的最小滚动偏移（无可见性变化返回 `None`）。
pub fn search_scroll_target_for_row(
    row_top: f32,
    row_height: f32,
    viewport_h: f32,
    current_top: f32,
) -> Option<f32> {
    let viewport = viewport_h.max(1.0);
    if row_top < current_top - 0.5 {
        Some((row_top - 8.0).max(0.0))
    } else if row_top + row_height > current_top + viewport + 0.5 {
        Some((row_top + row_height - viewport + 8.0).max(0.0))
    } else {
        None
    }
}

