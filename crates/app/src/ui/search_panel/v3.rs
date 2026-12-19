//! 搜索面板状态（第四版精修稿）：展开/宽度/高度/预览补间、来源菜单、筛选浮层、
//! 批量浮层、多选（外部只读保护）、最近搜索与返回搜索胶囊。
//!
//! OCR 与相似图属原型预设演示，本模块不接入假结果、不加模型、不做自然语言检索。

use gpui_kit::prelude::FluentBuilder;

use crate::motion::{Curve, Tween};

use super::batch::BatchPopupState;
use super::*;

pub const SEARCH_EXPAND_MS: f32 = 285.0;
pub const SEARCH_COLLAPSE_MS: f32 = 180.0;
pub const SEARCH_WIDTH_MS: f32 = 270.0;
/// 搜索第四版 `#peek { animation: peekIn .23s ease both }`。
pub const SEARCH_PREVIEW_FADE_MS: f32 = 230.0;
/// `peekIn` 起点向左偏移量（px），新预览从 -6px 滑入淡入。
pub const SEARCH_PREVIEW_SHIFT_PX: f32 = 6.0;
pub(super) const SPLIT_MIN_VIEWPORT_W: f32 = 860.0;
pub(crate) const SEARCH_COMPACT_WIDTH: f32 = 626.0;
pub(crate) const SEARCH_SPLIT_WIDTH: f32 = 948.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PreviewDetailRequest {
    pub library_gen: u64,
    pub request_id: u64,
    pub item_id: crate::api::ItemId,
}

pub struct SearchPanelV3State {
    pub expand_anim: Tween,
    /// 搜索面板连续宽度补间（单栏 626 ↔ 双栏预览 948，270ms 切换平滑不跳）。
    pub width_anim: Tween,
    /// 搜索托盘按内容高度连续补间（展开 285ms / 收起 180ms）。
    pub height_anim: Tween,
    /// 双栏选中切换预览淡入补间（230ms ease，旧图不动，仅预览层从 -6px 淡入）。
    pub preview_fade: Tween,
    pub preview_fade_key: Option<String>,
    /// 当前选中内部条目的异步详情缓存（按 `library_root` 隔离，供文件夹/批注预览使用）。
    pub preview_detail: Option<(std::path::PathBuf, crate::api::Item)>,
    pub preview_requested_id: Option<crate::api::ItemId>,
    /// 预览详情在途请求的身份（库代次 + 请求号 + 条目），迟到/跨库回包不得落缓存。
    pub(crate) preview_request: Option<PreviewDetailRequest>,
    pub(crate) preview_failed: Option<PreviewDetailRequest>,
    /// 分类行右端来源下拉是否展开；收起面板/清空/切库时重置。
    pub(crate) source_menu_open: bool,
    pub expanded: bool,
    /// 最近搜索仅手动打开，绝不在打开搜索面板时自动展开。
    pub history_open: bool,
    /// 第 4 版精修稿默认不自动开双栏，需用户主动切换；Esc 优先退出预览。
    pub preview_open: bool,
    /// 组合筛选浮层（浮在内容上方，不占布局）。
    pub filters_open: bool,
    /// 触发器按下时阻止面板空白区收起浮层，点击处理器随后自行切换开合。
    pub(crate) popup_trigger_pressed: bool,
    /// 组合筛选自动切到「图片」标签前的原标签；清掉条件后空词态恢复并回到最近记录。
    pub(crate) image_filter_prev_tab: Option<PanelType>,
    pub filters: PanelFilters,
    pub multi_mode: bool,
    pub checked_ids: Vec<String>,
    /// 批量操作浮层（打标签/移动：输入名称 → 取消/确认）。
    pub batch_popup: Option<BatchPopupState>,
    /// 返回搜索待恢复的稳定命中目标（外部回包后继续校正）。
    pub(crate) return_restore: Option<SearchReturnState>,
    /// 结果列表滚动句柄：返回搜索/关闭导出后保留滚动并把选中项滚入视口。
    pub results_scroll: gpui_kit::ScrollHandle,
    pub(crate) scroll_selected_pending: bool,
}

impl SearchPanelV3State {
    pub fn new(viewport_w: f32) -> Self {
        Self {
            expand_anim: Tween::new(0.0),
            width_anim: Tween::new(search_panel_v3_width(viewport_w, false)),
            height_anim: Tween::new(0.0),
            preview_fade: Tween::new(1.0),
            preview_fade_key: None,
            preview_detail: None,
            preview_requested_id: None,
            preview_request: None,
            preview_failed: None,
            source_menu_open: false,
            expanded: false,
            history_open: false,
            preview_open: false,
            filters_open: false,
            popup_trigger_pressed: false,
            image_filter_prev_tab: None,
            filters: PanelFilters::default(),
            multi_mode: false,
            checked_ids: Vec::new(),
            batch_popup: None,
            return_restore: None,
            results_scroll: gpui_kit::ScrollHandle::new(),
            scroll_selected_pending: false,
        }
    }

    pub fn reset_on_clear(&mut self) {
        self.history_open = false;
        self.preview_open = false;
        self.filters_open = false;
        self.popup_trigger_pressed = false;
        self.image_filter_prev_tab = None;
        self.filters.clear();
        self.multi_mode = false;
        self.checked_ids.clear();
        self.batch_popup = None;
        self.return_restore = None;
        self.preview_fade_key = None;
        self.preview_detail = None;
        self.preview_requested_id = None;
        self.preview_request = None;
        self.preview_failed = None;
        self.source_menu_open = false;
        self.results_scroll.set_offset(point(px(0.), px(0.)));
        self.scroll_selected_pending = false;
    }

    pub(crate) fn mark_popup_trigger_pressed(&mut self) {
        self.popup_trigger_pressed = true;
    }

    pub(crate) fn take_popup_trigger_pressed(&mut self) -> bool {
        std::mem::take(&mut self.popup_trigger_pressed)
    }

    /// 图片类筛选首次自动切到「图片」时记住原标签；用户手动切标签则作废。
    pub(crate) fn note_image_filter_tab(&mut self, current: PanelType) {
        if current != PanelType::Image && self.image_filter_prev_tab.is_none() {
            self.image_filter_prev_tab = Some(current);
        }
    }

    pub(crate) fn clear_image_filter_tab(&mut self) {
        self.image_filter_prev_tab = None;
    }

    pub(crate) fn take_image_filter_tab_restore(
        &mut self,
        query_empty: bool,
        source_all: bool,
    ) -> Option<PanelType> {
        if query_empty && source_all && !self.multi_mode && !self.filters.is_active() {
            self.image_filter_prev_tab.take()
        } else {
            None
        }
    }

    /// 为当前预览条目发起一次受身份保护的详情请求；同库同条目在途/已失败时不重复发。
    pub(crate) fn begin_preview_detail_request(
        &mut self,
        library_gen: u64,
        request_id: u64,
        item_id: &str,
    ) -> bool {
        let same = |req: &PreviewDetailRequest| req.library_gen == library_gen && req.item_id == item_id;
        if self.preview_request.as_ref().is_some_and(same)
            || self.preview_failed.as_ref().is_some_and(same)
        {
            return false;
        }
        self.preview_request = Some(PreviewDetailRequest {
            library_gen,
            request_id,
            item_id: item_id.to_string(),
        });
        self.preview_requested_id = Some(item_id.to_string());
        self.preview_failed = None;
        true
    }

    /// 回包仅匹配当前在途请求的库代次、请求号与条目；成功清空请求，失败记为当前条目不自动重试。
    pub(crate) fn settle_preview_detail_response(
        &mut self,
        library_gen: u64,
        request_id: u64,
        item_id: &str,
        ok: bool,
    ) -> bool {
        let matched = self.preview_request.as_ref().is_some_and(|req| {
            req.library_gen == library_gen && req.request_id == request_id && req.item_id == item_id
        });
        if !matched {
            return false;
        }
        let req = self.preview_request.take();
        self.preview_requested_id = None;
        if ok {
            self.preview_failed = None;
        } else {
            self.preview_failed = req;
        }
        true
    }
}

pub(crate) fn search_panel_v3_width(viewport_w: f32, preview_open: bool) -> f32 {
    if preview_open && viewport_w >= SPLIT_MIN_VIEWPORT_W {
        SEARCH_SPLIT_WIDTH.min((viewport_w * 0.95).max(540.0))
    } else {
        SEARCH_COMPACT_WIDTH.min((viewport_w * 0.95).max(240.0))
    }
}

pub(crate) fn sync_search_panel_width(
    v3: &mut SearchPanelV3State,
    target_w: f32,
    reduce_motion: bool,
    now: Instant,
) {
    if reduce_motion {
        v3.width_anim.jump(target_w);
    } else if (v3.width_anim.value(now) - target_w).abs() > 0.5 || !v3.width_anim.done(now) {
        v3.width_anim
            .retarget(target_w, SEARCH_WIDTH_MS, Curve::ExportRibbon, now);
    }
}

/// 判定搜索面板下方托盘是否应展开：
/// 打开为空时只显示单行横条；输入有效词、手动打开最近搜索、启用类型/来源/筛选/多选
/// 任一空词浏览条件时展开；IME 组字期间若有有效条件立即展开，否则保持当前态避免闪烁。
pub fn search_panel_should_expand(
    query: &str,
    scope: PanelScope,
    composing: bool,
    history_open: bool,
    has_browse: bool,
    currently_expanded: bool,
) -> bool {
    let has_text = !effective_panel_query(query, scope).1.trim().is_empty();
    let explicit = has_text || history_open || has_browse || scope != PanelScope::All;
    if composing {
        explicit || currently_expanded
    } else {
        explicit
    }
}

/// 仅在「展开 ↔ 收起」边沿触发一次 285ms / 180ms 补间；连续键入不重播；减弱动画直接落位。
pub fn sync_search_panel_expand(
    v3: &mut SearchPanelV3State,
    want_expanded: bool,
    reduce_motion: bool,
    now: Instant,
) -> bool {
    let target = if want_expanded { 1.0 } else { 0.0 };
    if want_expanded == v3.expanded {
        if reduce_motion && !v3.expand_anim.done(now) {
            v3.expand_anim.jump(target);
        }
        return false;
    }
    v3.expanded = want_expanded;
    if !want_expanded {
        v3.preview_open = false;
        v3.filters_open = false;
        v3.source_menu_open = false;
        v3.batch_popup = None;
    }
    if reduce_motion {
        v3.expand_anim.jump(target);
    } else if want_expanded {
        v3.expand_anim.retarget(1.0, SEARCH_EXPAND_MS, Curve::EaseOut, now);
    } else {
        v3.expand_anim.retarget(0.0, SEARCH_COLLAPSE_MS, Curve::EaseIn, now);
    }
    true
}

/// 分离已勾选条目中的内部可写 ID 与外部只读数量，保护外部图库只读语义。
pub fn partition_checked_internal(checked: &[String], hits: &[ItemSummary]) -> (Vec<String>, usize) {
    let mut internal = Vec::new();
    let mut external = 0usize;
    for id in checked {
        if let Some(item) = hits.iter().find(|h| &h.id == id) {
            if item.origin.is_some() {
                external += 1;
            } else {
                internal.push(id.clone());
            }
        }
    }
    (internal, external)
}

/// 搜索面板打开期间的本地导出浮层必须叠在搜索层之上：不销毁搜索面板，
/// 取消/完成/关闭导出后查询、筛选、勾选、预览与滚动现场原样保留。
pub fn search_export_overlay_above_search(
    search_panel_open: bool,
    image_export_open: bool,
) -> bool {
    search_panel_open && image_export_open
}

impl AppView {
    pub(crate) fn reopen_last_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.navigation.last_search_return.take() else {
            return;
        };
        if self.navigation.search_panel.is_none() {
            self.open_search_panel(window, cx);
        }
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            panel.scope = state.scope;
            panel.type_tab = state.type_tab;
            panel.source_filter = state.source_filter;
            panel.v3.filters = state.filters.clone();
            panel.v3.preview_open = state.preview_open;
        }
        let browse_empty = state.query.trim().is_empty()
            && self
                .navigation
                .search_panel
                .as_ref()
                .is_some_and(|panel| panel.has_browse_criteria());
        if !state.query.trim().is_empty() || browse_empty {
            self.search_panel_set_query(&state.query, window, cx);
        }
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            panel.v3.return_restore = Some(state);
            panel.begin_return_restore();
            let fh = panel.input.read(cx).focus_handle(cx);
            fh.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn render_return_to_search_pill(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.navigation.last_search_return.as_ref()?;
        let p = self.palette;
        Some(
            h_flex()
                .ml(px(6.)).h(px(28.)).pl(px(9.)).pr(px(5.)).gap(px(4.))
                .rounded(px(999.)).bg(p.raised).border_1().border_color(p.divider)
                .items_center()
                .child(
                    h_flex()
                        .id("tb:return-search").gap(px(4.)).items_center().cursor_pointer()
                        .text_size(px(12.)).text_color(p.text_secondary)
                        .hover(|h| h.text_color(p.text))
                        .child(icon_el(IconName::ArrowLeft, 12.5, p.text_tertiary))
                        .child(crate::i18n::t("返回搜索"))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.reopen_last_search(window, cx);
                        })),
                )
                .child(
                    div()
                        .id("tb:return-search-dismiss")
                        .w(px(18.)).h(px(18.)).rounded(px(9.)).flex().items_center().justify_center().cursor_pointer()
                        .hover(|h| h.bg(p.hover))
                        .child(icon_el(IconName::X, 10., p.text_tertiary))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.navigation.last_search_return = None;
                            cx.notify();
                        })),
                ),
        )
    }

    pub(super) fn handle_search_row_click(
        &mut self,
        flat: usize,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            if panel.v3.filters_open || panel.v3.source_menu_open {
                panel.v3.filters_open = false;
                panel.v3.source_menu_open = false;
            }
        }
        let (multi, preview_open, img_id) = {
            let Some(panel) = self.navigation.search_panel.as_ref() else { return; };
            let img_id = match panel.hit_at(flat) {
                Some(PanelHit::Title(item)) if item.kind == ItemKind::Image => Some(item.id.clone()),
                _ => None,
            };
            let split = super::preview::search_split_visible(
                panel.v3.expanded,
                panel.v3.preview_open,
                panel.flat_rows(),
                self.viewport_w,
            );
            (panel.v3.multi_mode, split, img_id)
        };
        if multi {
            if let Some(panel) = self.navigation.search_panel.as_mut() {
                panel.selected = flat;
                if let Some(id) = img_id {
                    super::state::toggle_checked_id(&mut panel.v3.checked_ids, &id);
                }
            }
            cx.notify();
            return;
        }
        if preview_open && click_count < 2 {
            if let Some(panel) = self.navigation.search_panel.as_mut() {
                panel.selected = flat;
            }
            cx.notify();
            return;
        }
        self.panel_open_hit(flat, window, cx);
    }
}
