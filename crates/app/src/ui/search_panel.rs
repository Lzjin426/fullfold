//! Ctrl+K 全局搜索浮层（第四版精修稿）：紧凑 626 / 双栏 948、61px 顶栏、
//! 6 类型分类行 + 来源下拉、组合筛选浮层、最近搜索/最近打开、多选批量与预览分栏。
//!
//! 查询内部走 `shared_backend` 的同步小查询；图像/全部范围另在后台附带活跃外部图片索引命中
//! （只读已有索引、按需同步，不搜正文与 Apple），合并结果同样不写入主列表。
//! OCR 与相似图属原型预设演示，本模块不接入假结果、不加模型、不做自然语言检索。

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use web_time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Enter, Escape, Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::api::{AnnotationHit, BodyHit, FolderHit, ItemKind, ItemSummary};
use crate::motion::{Spring, overlay_frame};
use crate::palette::{alpha_mul, inner_border_radius, mix};
use crate::ui::widgets::*;
use crate::{AppSpace, AppView, NavSel};

mod actions;
mod batch;
mod filter_ui;
mod filters;
mod frame;
mod grid;
mod header_ui;
mod model;
mod popup;
mod preview;
mod preview_extras;
mod preview_model;
mod recent_ui;
mod render;
mod results_ui;
mod sources;
mod state;
mod v3;

pub use batch::{BatchPopupState, PendingFolderMove, SearchBatchKind, search_batch_export_ids};
pub use filters::{
    ColorBucket, FILTER_EXTS, FilterRating, FilterSite, FilterTime, ImageSizeBucket, PanelFilters,
    classify_color_hex, item_has_color, item_site_bucket, matches_time, now_ms,
};
use model::panel_tab_direction;
pub(crate) use model::SEARCH_PANEL_TOP_ANCHOR;
pub use model::{
    PanelScope, PanelSourceFilter, PanelType, PanelViewState, RecentOpenedEntry, SearchReturnHit,
    SearchReturnState, count_panel_sources, count_panel_types, effective_panel_query,
    filter_panel_title_hits, merge_panel_title_hits, ordered_title_indices, panel_browse_active,
    panel_type_count, panel_view_state, panel_view_state_with_external, parse_panel_query,
    plan_panel_groups, scope_switch_query, search_multi_button_visible, title_highlight_spans,
};
pub use results_ui::{search_selected_row_y_range, search_selected_scroll_target};
pub(crate) use sources::{SearchSourceRowPlacement, search_source_row_placement};
pub use state::{search_scroll_target_for_row, toggle_checked_id};
pub use v3::{
    SEARCH_COLLAPSE_MS, SEARCH_EXPAND_MS, SearchPanelV3State, partition_checked_internal,
    search_export_overlay_above_search, search_panel_should_expand, sync_search_panel_expand,
};

/// 面板输入去抖；芯片点击等显式动作不等去抖。
pub const PANEL_DEBOUNCE_MS: u64 = 140;
/// 面板每组一次性最多取回的结果数；更多靠「查看全部」切换类型标签。
const PANEL_LIMIT: usize = 40;
/// 每组最多展示的行数（旧分组上限，保留导出常量兼容外部调用）。
pub const PANEL_GROUP_CAP: usize = 8;
/// 会话内最近搜索的保留条数。
const PANEL_RECENT_MAX: usize = 7;

/// 面板子状态。
pub struct SearchPanel {
    pub input: Entity<InputState>,
    /// 输入框原文（含前缀）。
    pub query: String,
    pub scope: PanelScope,
    /// 分类行当前类型标签（全部/图片/文章/视频/批注/文件夹）。
    pub type_tab: PanelType,
    /// 去前缀后的搜索词快照，渲染高亮用。
    pub text: String,
    /// 标题/元数据命中（内部 + 活跃外部图像合并，图像在前，行内图标区分来源）。
    pub title_hits: Vec<ItemSummary>,
    pub title_total: usize,
    /// 内部图库标题命中（不含外部），供外部异步回包后重新合并。
    pub(crate) internal_title_hits: Vec<ItemSummary>,
    pub(crate) internal_title_total: usize,
    /// 活跃外部图片命中（只读摘要，带 origin）。
    pub(crate) external_hits: Vec<ItemSummary>,
    pub(crate) external_total: usize,
    /// 外部图片查询在途（内部零命中时保持“搜索中”，有命中先展示内部）。
    pub(crate) external_pending: bool,
    /// 当前面板外部查询代次；迟到回包严格丢弃。
    pub(crate) external_generation: u64,
    /// 当前来源筛选（全部 / Fullfold / Quiet / Obsidian / 本机文件夹 / Eagle）。
    pub(crate) source_filter: PanelSourceFilter,
    /// 外部来源查询级错误文案（不覆盖本地结果）。
    pub(crate) external_error: Option<String>,
    /// 本次查询中离线/不可读的外部仓库名称列表。
    pub(crate) offline_repos: Vec<String>,
    /// 本次查询中同步失败的外部仓库名称列表。
    pub(crate) failed_repos: Vec<String>,
    /// 仅正文命中，相关度排序；`snippet` 内词用 `\u{1}`…`\u{2}` 标记。
    pub body_hits: Vec<BodyHit>,
    pub body_total: usize,
    /// 真实划词高亮/批注命中。
    pub annotation_hits: Vec<AnnotationHit>,
    pub annotation_total: usize,
    /// 真实文件夹名/路径命中。
    pub folder_hits: Vec<FolderHit>,
    pub folder_total: usize,
    /// 平铺选择下标：按展示顺序落在可见命中行上。
    pub selected: usize,
    pub debounce_at: Option<Instant>,
    /// 最近一次真正执行查询时的去前缀词；渲染期间与新输入不一致视为「搜索中」。
    pub queried_text: String,
    pub error: Option<String>,
    pub anim: Spring,
    pub v3: v3::SearchPanelV3State,
    pub closing: bool,
    /// IME 组合态下按下的 Esc/Enter 已由 InputState 消费，按键层只清标记。
    pub ime_key_consumed: Rc<Cell<bool>>,
    pub _sub: Subscription,
}

/// 平铺结果行数（不含组标题）；无命中时为空。
pub fn flat_row_count(title: usize, body: usize) -> usize {
    title + body
}

/// 面板里命中的一行。
pub enum PanelHit<'a> {
    /// 标题命中。
    Title(&'a ItemSummary),
    /// 仅正文命中。
    Body(&'a BodyHit),
    /// 批注命中。
    Annotation(&'a AnnotationHit),
    /// 文件夹命中。
    Folder(&'a FolderHit),
}

impl AppView {
    /// Ctrl+K 打开全局搜索面板；已有其他模态浮层时不抢焦点。
    pub fn open_search_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.navigation.search_panel.is_some() {
            return;
        }
        if self.window_controls.settings_tab.is_some() || self.video.close_guard_open {
            return;
        }
        self.dismiss_transient_overlays();
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::t("搜索文章、图片、批注…"))
        });
        crate::telemetry::increment("search_open");
        let sub = cx.subscribe_in(&input, window, {
            let input = input.clone();
            move |this, _, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    let next = input.read(cx).value().to_string();
                    let (composing, rm, now) = (
                        input.read(cx).is_composing(),
                        (cx.reduce_motion() || !crate::motion::ui_motion_enabled()),
                        Instant::now(),
                    );
                    if let Some(panel) = &mut this.navigation.search_panel {
                        if !next.trim().is_empty() {
                            panel.v3.history_open = false;
                        }
                        let want = search_panel_should_expand(
                            &next,
                            panel.scope,
                            composing,
                            panel.v3.history_open,
                            panel.has_browse_criteria(),
                            panel.v3.expanded,
                        );
                        let toggled = sync_search_panel_expand(&mut panel.v3, want, rm, now);
                        if next != panel.query {
                            panel.query = next;
                            panel.debounce_at = Some(now);
                            panel.v3.filters_open = false;
                            panel.v3.source_menu_open = false;
                            cx.notify();
                        } else if toggled {
                            cx.notify();
                        }
                    }
                }
            }
        });
        let mut anim = Spring::new(0.0);
        if (cx.reduce_motion() || !crate::motion::ui_motion_enabled()) {
            anim.snap(1.0);
        } else {
            anim.set(1.0);
        }
        self.navigation.search_panel = Some(SearchPanel {
            input: input.clone(),
            query: String::new(),
            scope: PanelScope::All,
            type_tab: PanelType::All,
            text: String::new(),
            title_hits: Vec::new(),
            title_total: 0,
            internal_title_hits: Vec::new(),
            internal_title_total: 0,
            external_hits: Vec::new(),
            external_total: 0,
            external_pending: false,
            external_generation: 0,
            source_filter: PanelSourceFilter::All,
            external_error: None,
            offline_repos: Vec::new(),
            failed_repos: Vec::new(),
            body_hits: Vec::new(),
            body_total: 0,
            annotation_hits: Vec::new(),
            annotation_total: 0,
            folder_hits: Vec::new(),
            folder_total: 0,
            selected: 0,
            debounce_at: None,
            queried_text: String::new(),
            error: None,
            anim,
            v3: v3::SearchPanelV3State::new(self.viewport_w),
            closing: false,
            ime_key_consumed: Rc::new(Cell::new(false)),
            _sub: sub,
        });
        self.navigation.pending_panel_open = None;
        self.navigation.pending_panel_find = None;
        self.navigation.pending_panel_highlight = None;
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn focus_or_open_system_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.video.close_guard_open {
            return;
        }
        let reduce_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        if let Some(panel) = &mut self.navigation.search_panel {
            panel.closing = false;
            if reduce_motion {
                panel.anim.snap(1.0);
            } else {
                panel.anim.set(1.0);
            }
            panel.input.read(cx).focus_handle(cx).focus(window, cx);
            cx.notify();
        } else {
            self.open_search_panel(window, cx);
        }
    }

    /// 开始关闭（走收场动画）；焦点还给主网格。
    pub fn close_search_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reduce_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        let Some(panel) = &mut self.navigation.search_panel else {
            return;
        };
        if !panel.closing {
            panel.closing = true;
            if reduce_motion {
                panel.anim.snap(0.0);
            } else {
                panel.anim.set(0.0);
            }
        }
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    /// 每帧推进：收场衰减与输入去抖；返回是否仍需帧。
    pub fn tick_search_panel(&mut self, dt: f32, cx: &mut Context<Self>) -> bool {
        let Some(panel) = self.navigation.search_panel.as_mut() else {
            return false;
        };
        let now = Instant::now();
        let mut active = panel.anim.step(dt)
            || !panel.v3.expand_anim.done(now)
            || !panel.v3.width_anim.done(now)
            || !panel.v3.height_anim.done(now)
            || !panel.v3.preview_fade.done(now);
        if panel.closing {
            if panel.anim.value < 0.02 {
                self.navigation.search_panel = None;
                return true;
            }
            return true;
        }
        if let Some(at) = panel.debounce_at {
            if at.elapsed() >= Duration::from_millis(PANEL_DEBOUNCE_MS) {
                panel.debounce_at = None;
                self.run_search_panel_query(cx);
            }
            active = true;
        }
        active
    }
}

#[cfg(test)]
mod tests {
    use super::{flat_row_count, render::split_snippet};

    #[test]
    fn flat_rows_count_only_visible_hits() {
        assert_eq!(flat_row_count(0, 0), 0);
        assert_eq!(flat_row_count(2, 0), 2);
        assert_eq!(flat_row_count(2, 3), 5);
    }

    #[test]
    fn snippet_markers_split_into_clean_text_and_spans() {
        let (text, spans) = split_snippet("…前文 \u{1}海边落日\u{2} 中段 \u{1}海边\u{2} 后文…");
        assert_eq!(text, "…前文 海边落日 中段 海边 后文…");
        assert_eq!(spans, vec![(10, 22), (30, 36)]);
        let (text, spans) = split_snippet("\u{1}设计\u{2}系统");
        assert_eq!(text, "设计系统");
        assert_eq!(spans, vec![(0, 6)]);
        let (text, spans) = split_snippet("普通摘要");
        assert_eq!(text, "普通摘要");
        assert!(spans.is_empty());
    }
}

#[cfg(test)]
#[path = "../../tests/unit/search_panel_external_tests.rs"]
mod panel_external_tests;
