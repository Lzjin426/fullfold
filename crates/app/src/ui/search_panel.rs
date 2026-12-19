//! Ctrl+K 全局搜索浮层：极简 Spotlight / Raycast 风格。
//!
//! - 顶行 61px 纯净输入栏：放大镜、`搜索...` 占位、圆形清除按钮、
//!   右侧无底槽范围开关「全部｜图像｜剪藏」；Esc 直接关闭并归还焦点；
//! - 空态自动收成单行，不渲染说明区与底栏；有命中才展开结果列表与极简底栏；
//! - 兼容「图:」「集:」前缀（全角冒号亦可），前缀与右侧开关共用同一套范围语义；
//! - 键盘流：↑↓ 选择、Enter 打开、Tab / Shift+Tab 切换范围、Esc 关闭；
//! - 底栏「在列表中筛选全部」把面板词落到就地过滤，并保留条件芯片语义；
//! - 正文命中点击后打开剪藏并定位到匹配位置；拼音联想属 P3，这里不造假控件。
//!
//! 查询内部走 `shared_backend` 的同步小查询；图像/全部范围另在后台附带活跃外部图片索引命中
//! （只读已有索引、按需同步，不搜正文与 Apple），合并结果同样不写入主列表。

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use web_time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Enter, Escape, Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::api::{BodyHit, ItemKind, ItemSummary};
use crate::motion::{Spring, overlay_frame};
use crate::palette::{alpha_mul, inner_border_radius, mix};
use crate::ui::widgets::*;
use crate::{AppSpace, AppView, NavSel};

mod frame;
mod model;
pub use model::{
    PanelScope, PanelSourceFilter, PanelViewState, count_panel_sources, effective_panel_query,
    filter_panel_title_hits, merge_panel_title_hits, ordered_title_indices, panel_view_state,
    panel_view_state_with_external, parse_panel_query, scope_switch_query, title_highlight_spans,
    SearchReturnHit, SearchReturnState,
};
pub use v3::{
    partition_checked_internal, search_panel_should_expand, sync_search_panel_expand,
    ImageOrientation, ImageSizeBucket, PanelFilters, SearchPanelV3State, SEARCH_COLLAPSE_MS,
    SEARCH_EXPAND_MS,
};
use model::panel_tab_direction;

/// 面板输入去抖；芯片点击等显式动作不等去抖。
pub const PANEL_DEBOUNCE_MS: u64 = 140;
/// 面板每组一次性最多取回的结果数；更多靠「查看全部」回到就地过滤。
const PANEL_LIMIT: usize = 40;
/// 每组最多展示的行数，保持面板安静紧凑（容纳内部+活跃外部图像合并命中）。
pub const PANEL_GROUP_CAP: usize = 8;
/// 会话内最近搜索的保留条数。
const PANEL_RECENT_MAX: usize = 6;

/// 面板子状态。
pub struct SearchPanel {
    pub input: Entity<InputState>,
    /// 输入框原文（含前缀）。
    pub query: String,
    pub scope: PanelScope,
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
    /// 当前来源筛选（全部 / Fullfold / Quiet / Obsidian / 本机）。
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
}

impl SearchPanel {
    pub fn title_shown(&self) -> usize {
        self.title_hits.len().min(PANEL_GROUP_CAP)
    }

    pub fn body_shown(&self) -> usize {
        if !self.source_filter.includes_internal_body() {
            return 0;
        }
        self.body_hits.len().min(PANEL_GROUP_CAP)
    }

    /// 平铺行数（不含组标题）：按展示行数计算，键盘选择不会落到不可见行上。
    pub fn flat_rows(&self) -> usize {
        flat_row_count(self.title_shown(), self.body_shown())
    }

    /// 结果行的稳定展示顺序：图像标题命中在前，剪藏标题命中在后。
    pub fn ordered_title_indices(&self) -> Vec<usize> {
        let kinds: Vec<ItemKind> = self
            .title_hits
            .iter()
            .take(self.title_shown())
            .map(|item| item.kind)
            .collect();
        ordered_title_indices(&kinds, kinds.len())
    }

    pub fn hit_at(&self, flat: usize) -> Option<PanelHit<'_>> {
        let order = self.ordered_title_indices();
        if flat < order.len() {
            return self.title_hits.get(*order.get(flat)?).map(PanelHit::Title);
        }
        self.body_hits.get(flat - order.len()).map(PanelHit::Body)
    }

    /// 重新合并内部命中与外部图片命中，按当前来源筛选，并同步合并后总数。
    pub(crate) fn rebuild_title_hits(&mut self) {
        let merged = merge_panel_title_hits(&self.internal_title_hits, &self.external_hits);
        let mut hits = filter_panel_title_hits(&merged, self.source_filter);
        if self.v3.filters.is_active() {
            hits.retain(|item| self.v3.filters.matches(item));
        }
        self.title_hits = hits;
        self.title_total = self.internal_title_total.saturating_add(self.external_total);
    }
}

impl AppView {
    /// Ctrl+K 打开全局搜索面板；已有其他模态浮层时不抢焦点。
    pub fn open_search_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.navigation.search_panel.is_some() {
            return;
        }
        // 仅独立设置大弹窗真正占用键盘时避让；列表、图库、阅读器、外部仓库与
        // 其他瞬态浮层（右键菜单 / 筛选弹层）一律由搜索浮层顶替并收起。
        if self.window_controls.settings_tab.is_some() || self.video.close_guard_open {
            return;
        }
        self.dismiss_transient_overlays();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("搜索...")));
        crate::telemetry::increment("search_open");
        let sub = cx.subscribe_in(&input, window, {
            let input = input.clone();
            move |this, _, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    let next = input.read(cx).value().to_string();
                    let (composing, rm, now) = (input.read(cx).is_composing(), (cx.reduce_motion() || !crate::motion::ui_motion_enabled()), Instant::now());
                    if let Some(panel) = &mut this.navigation.search_panel {
                        if !next.trim().is_empty() { panel.v3.history_open = false; }
                        let want = search_panel_should_expand(&next, panel.scope, composing, panel.v3.history_open, panel.v3.filters.is_active(), panel.v3.expanded);
                        let toggled = sync_search_panel_expand(&mut panel.v3, want, rm, now);
                        if next != panel.query {
                            panel.query = next;
                            panel.debounce_at = Some(now);
                            cx.notify();
                        } else if toggled { cx.notify(); }
                    }
                }
            }
        });
        let mut anim = Spring::new(0.0);
        if (cx.reduce_motion() || !crate::motion::ui_motion_enabled()) { anim.snap(1.0); } else { anim.set(1.0); }
        self.navigation.search_panel = Some(SearchPanel {
            input: input.clone(),
            query: String::new(),
            scope: PanelScope::All,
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
        // 新开面板总是从干净状态开始：清掉上次未消费的打开/定位意图。
        self.navigation.pending_panel_open = None;
        self.navigation.pending_panel_find = None;
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn focus_or_open_system_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.video.close_guard_open {
            return;
        }
        let reduce_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        if let Some(panel) = &mut self.navigation.search_panel {
            panel.closing = false;
            if reduce_motion { panel.anim.snap(1.0); } else { panel.anim.set(1.0); }
            panel.input.read(cx).focus_handle(cx).focus(window, cx);
            cx.notify();
        } else {
            self.open_search_panel(window, cx);
        }
    }

    /// 开始关闭（走收场动画）；焦点还给主网格。
    pub fn close_search_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reduce_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        let Some(panel) = &mut self.navigation.search_panel else { return; };
        if !panel.closing {
            panel.closing = true;
            if reduce_motion { panel.anim.snap(0.0); } else { panel.anim.set(0.0); }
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

    fn run_search_panel_query(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.navigation.search_panel else { return; };
        panel.v3.return_restore = None;
        // 前缀优先，其次右侧范围开关；不要把前缀范围写回开关状态，
        // 否则用户删掉「图:」后范围会诡异地留在图像空间。
        let (scope, text) = effective_panel_query(&panel.query, panel.scope);
        let text = text.trim().to_string();
        panel.text = text.clone();
        panel.queried_text = text.clone();
        panel.selected = 0;
        panel.error = None;
        panel.internal_title_hits.clear();
        panel.internal_title_total = 0;
        panel.external_hits.clear();
        panel.external_total = 0;
        panel.external_pending = false;
        panel.external_error = None;
        panel.offline_repos.clear();
        panel.failed_repos.clear();
        if scope == PanelScope::Clips || text.is_empty() {
            panel.source_filter = PanelSourceFilter::All;
        }
        if text.is_empty() {
            panel.title_hits.clear();
            panel.title_total = 0;
            panel.body_hits.clear();
            panel.body_total = 0;
            cx.notify();
            self.request_panel_external_search("");
            return;
        }
        let backend = self.bg.shared_backend.lock().ok().and_then(|g| g.clone());
        let result: Result<_, String> = match backend {
            Some(b) => b
                .search_groups(
                    &text,
                    scope.scope_filter(),
                    PANEL_LIMIT.min(PANEL_GROUP_CAP * 4),
                )
                .map_err(|e| e.to_string()),
            None => Err(crate::i18n::t("尚未打开储存库").to_string()),
        };
        let Some(panel) = &mut self.navigation.search_panel else {
            return;
        };
        match result {
            Ok(groups) => {
                panel.internal_title_total = groups.title_total;
                panel.internal_title_hits = groups.title_hits;
                panel.body_total = groups.body_total;
                panel.body_hits = groups.body_hits;
            }
            Err(e) => {
                panel.error = Some(e);
                panel.internal_title_hits.clear();
                panel.internal_title_total = 0;
                panel.body_hits.clear();
                panel.body_total = 0;
            }
        }
        panel.rebuild_title_hits();
        if panel.selected >= panel.flat_rows() {
            panel.selected = panel.flat_rows().saturating_sub(1);
        }
        cx.notify();
        // 图像/全部范围附带活跃外部图片命中；剪藏范围不接外部，也不搜外部正文。
        let external_text = if scope == PanelScope::Clips {
            ""
        } else {
            text.as_str()
        };
        self.request_panel_external_search(external_text);
        cx.notify();
    }

    /// 键盘选择移动；无命中时不动作。
    pub fn move_search_panel_selection(&mut self, dir: i32, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.navigation.search_panel else {
            return;
        };
        let rows = panel.flat_rows();
        if rows == 0 {
            return;
        }
        let cur = panel.selected.min(rows - 1) as i32;
        panel.selected = (cur + dir).clamp(0, rows as i32 - 1) as usize;
        cx.notify();
    }

    /// 点击右侧范围开关：清掉冲突前缀、切换范围并立即重查（不等去抖）。
    pub fn set_search_panel_scope(
        &mut self,
        scope: PanelScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.navigation.search_panel.as_mut() else {
            return;
        };
        let next_query = if parse_panel_query(&panel.query).0 == PanelScope::All {
            panel.query.clone()
        } else {
            scope_switch_query(&panel.query).trim().to_string()
        };
        panel.scope = scope;
        panel.query = next_query.clone();
        panel.debounce_at = None;
        let input = panel.input.clone();
        input.update(cx, |state, cx| state.set_value(next_query, window, cx));
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        self.run_search_panel_query(cx);
    }

    /// Tab / Shift+Tab 循环范围；若当前由前缀驱动，则一并清理前缀。
    pub fn cycle_search_panel_scope(
        &mut self,
        dir: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.navigation.search_panel.as_ref() else {
            return;
        };
        let current = effective_panel_query(&panel.query, panel.scope).0;
        self.set_search_panel_scope(current.cycle(dir), window, cx);
    }

    /// Tab / Shift+Tab 动作捕获入口：始终消费按键并把光标留在搜索输入框；
    /// 输入法组字或收场动画期间只吞键不切换。
    pub(crate) fn handle_search_panel_tab(
        &mut self,
        dir: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.navigation.search_panel else {
            return false;
        };
        if panel.closing || panel.input.read(cx).is_composing() {
            return true;
        }
        self.cycle_search_panel_scope(dir, window, cx);
        true
    }

    /// 清空输入但保持焦点；范围开关保持不变，空态立即收成单行。
    pub fn clear_search_panel_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reduce_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        let Some(panel) = self.navigation.search_panel.as_mut() else { return; };
        panel.query.clear();
        panel.scope = PanelScope::All;
        panel.v3.reset_on_clear();
        sync_search_panel_expand(&mut panel.v3, false, reduce_motion, Instant::now());
        panel.text.clear();
        panel.queried_text.clear();
        panel.debounce_at = None;
        panel.selected = 0;
        panel.title_hits.clear();
        panel.title_total = 0;
        panel.internal_title_hits.clear();
        panel.internal_title_total = 0;
        panel.external_hits.clear();
        panel.external_total = 0;
        panel.external_pending = false;
        panel.external_error = None;
        panel.offline_repos.clear();
        panel.failed_repos.clear();
        panel.source_filter = PanelSourceFilter::All;
        panel.body_hits.clear();
        panel.body_total = 0;
        panel.error = None;
        let input = panel.input.clone();
        input.update(cx, |state, cx| state.set_value("", window, cx));
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        self.request_panel_external_search("");
        cx.notify();
    }

    /// 面板按键统一入口（shell capture 与全局兜底共用）。返回 true 表示已消费。
    pub fn handle_search_panel_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.navigation.search_panel else {
            return false;
        };
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        if self.shortcut_matches("search.panel", key, mods) {
            self.close_search_panel(window, cx);
            return true;
        }
        let consumed = panel.ime_key_consumed.replace(false);
        let composing = panel.input.read(cx).is_composing();
        let closing = panel.closing;
        // Tab / Shift+Tab：循环「全部 → 图像 → 剪藏」。Input 的 IndentInline /
        // OutdentInline 动作已由 shell capture_action 先行接管；这里是兜底。
        if key == "tab" {
            if consumed || closing {
                return true;
            }
            if let Some(dir) = panel_tab_direction(
                key,
                mods.shift,
                composing,
                closing,
                ev.is_held,
                mods.control || mods.platform,
                mods.alt,
            ) {
                self.cycle_search_panel_scope(dir, window, cx);
            }
            return true;
        }
        if !matches!(key, "escape" | "enter" | "return" | "up" | "down") {
            return false;
        }
        if consumed
            || composing
            || closing
            || ev.is_held
            || mods.shift
            || mods.control
            || mods.platform
            || mods.alt
        {
            return true;
        }
        match key {
            "escape" => {
                if self.navigation.search_panel.as_ref().is_some_and(|p| p.v3.filters_open) {
                    if let Some(p) = self.navigation.search_panel.as_mut() { p.v3.filters_open = false; p.v3.source_menu_open = false; }
                    cx.notify();
                } else if self.navigation.search_panel.as_ref().is_some_and(|p| {
                    preview::search_split_visible(
                        p.v3.expanded,
                        p.v3.preview_open,
                        p.flat_rows(),
                        self.viewport_w,
                    )
                }) {
                    if let Some(p) = self.navigation.search_panel.as_mut() { p.v3.preview_open = false; }
                    cx.notify();
                } else {
                    self.close_search_panel(window, cx);
                }
            }
            "up" => self.move_search_panel_selection(-1, cx),
            "down" => self.move_search_panel_selection(1, cx),
            "enter" | "return" => self.activate_search_panel(window, cx),
            _ => {}
        }
        true
    }

    /// Enter / 点击一条命中：打开对应条目。
    pub(crate) fn activate_search_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &self.navigation.search_panel else {
            return;
        };
        if panel.flat_rows() == 0 {
            return;
        }
        let flat = panel.selected.min(panel.flat_rows() - 1);
        self.panel_open_hit(flat, window, cx);
    }

    /// 打开一条命中：标题命中按原逻辑直接开/挂起；正文命中打开剪藏并定位。
    pub fn panel_open_hit(&mut self, flat: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &self.navigation.search_panel else {
            return;
        };
        let text = panel.text.clone();
        let raw = panel.query.clone();
        enum OwnedHit {
            Title(ItemSummary),
            Body(BodyHit),
        }
        let hit = match panel.hit_at(flat) {
            Some(PanelHit::Title(item)) => OwnedHit::Title(item.clone()),
            Some(PanelHit::Body(body)) => OwnedHit::Body(body.clone()),
            None => return,
        };
        let return_state = SearchReturnState::capture(panel, flat);
        self.push_panel_recent(raw);
        self.navigation.last_search_return = return_state;
        // 打开动作立即收起面板：避免收场动画期间键入漏进就地搜索框，并把焦点还给主网格（确保详情首次 Esc 生效）。
        self.navigation.search_panel = None;
        self.grid_focus.focus(window, cx);
        match hit {
            OwnedHit::Title(item) => {
                if let Some(origin) = item.origin.clone() {
                    // 外部只读图片命中：进入所属外部仓库并定位打开，不走内部条目通道。
                    if self.space != AppSpace::Gallery {
                        self.set_space(AppSpace::Gallery, window, cx);
                    }
                    self.open_external_result(&origin, window, cx);
                    cx.notify();
                    return;
                }
                let target = match item.kind {
                    ItemKind::Image => AppSpace::Gallery,
                    _ => AppSpace::Clips,
                };
                if target == self.space {
                    if let Some(ix) = self.collection.items.iter().position(|i| i.id == item.id) {
                        self.collection.selection = vec![self.collection.items[ix].id.clone()];
                        self.collection.anchor_ix = Some(ix);
                        self.load_selection();
                        self.open_any(ix, window, cx);
                        cx.notify();
                        return;
                    }
                    // 当前就地筛选里没有它：先清空可能把它排除的条件芯片/限定导航，
                    // 再落面板词过滤一次，落地后按 id 打开。
                    self.clear_filters_for_hit_jump();
                    if !text.is_empty() {
                        self.apply_inplace_search_text(&text, window, cx);
                    }
                    self.navigation.pending_panel_open = Some(item.id);
                    self.request_query(true);
                    cx.notify();
                    return;
                }
                if !text.is_empty() {
                    self.apply_inplace_search_text(&text, window, cx);
                }
                self.clear_filters_for_hit_jump();
                self.navigation.pending_panel_open = Some(item.id);
                self.set_space(target, window, cx);
                cx.notify();
            }
            OwnedHit::Body(body) => {
                // 正文命中只可能来自剪藏：打开该文章并把查询词交给阅读器定位。
                // 已在当前列表里就直接打开（对齐标题命中语义：不改变就地筛选）；
                // 不在（跨空间或被就地筛选排除）才落面板词再定位打开。
                self.navigation.pending_panel_find = Some(text.clone());
                if self.space == AppSpace::Clips {
                    if let Some(ix) = self.collection.items.iter().position(|i| i.id == body.id) {
                        self.collection.selection = vec![self.collection.items[ix].id.clone()];
                        self.collection.anchor_ix = Some(ix);
                        self.load_selection();
                        self.open_any(ix, window, cx);
                        cx.notify();
                        return;
                    }
                }
                if !text.is_empty() {
                    self.apply_inplace_search_text(&text, window, cx);
                }
                self.clear_filters_for_hit_jump();
                self.navigation.pending_panel_open = Some(body.id);
                if self.space != AppSpace::Clips {
                    self.set_space(AppSpace::Clips, window, cx);
                }
                self.request_query(true);
                cx.notify();
            }
        }
    }

    /// 命中不在当前列表时，清空可能把它排除的就地筛选：条件芯片与
    /// 标签/文件夹等限定导航（含收件箱、未读、已归档），保证跳转后可见。
    fn clear_filters_for_hit_jump(&mut self) {
        self.leave_clip_images_view();
        if matches!(
            self.navigation.nav,
            NavSel::Unread
                | NavSel::Inbox
                | NavSel::Archived
                | NavSel::Highlighted
                | NavSel::Uncategorized
                | NavSel::Untagged
                | NavSel::Tag(_)
                | NavSel::Folder(_)
        ) {
            self.navigation.nav = NavSel::All;
        }
        self.navigation.conds.clear();
    }

    /// 「查看全部」：把面板词落到就地过滤。
    /// 同空间保留已选条件；跨空间按既有空间隔离语义重置条件（另见交付说明）。
    fn panel_view_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &self.navigation.search_panel else {
            return;
        };
        let (scope, text) = effective_panel_query(&panel.query, panel.scope);
        let text = text.trim().to_string();
        if text.is_empty() {
            self.close_search_panel(window, cx);
            return;
        }
        self.push_panel_recent(panel.query.clone());
        self.navigation.search_panel = None;
        let target = match scope {
            PanelScope::Images => Some(AppSpace::Gallery),
            PanelScope::Clips => Some(AppSpace::Clips),
            PanelScope::All => None,
        };
        if let Some(target) = target {
            if target != self.space {
                self.set_space(target, window, cx);
            }
        }
        self.navigation.search_open = true;
        self.apply_inplace_search_text(&text, window, cx);
        self.request_query(true);
        let fh = self.navigation.search.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        self.hist_push();
        cx.notify();
    }

    /// 把词写进就地搜索框：先同步镜像，再 set_value（Change 观察者看到同值即不再触发去抖）。
    pub fn apply_inplace_search_text(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigation.search_text = text.to_string();
        self.navigation.search_dirty_at = Some(Instant::now());
        let input = self.navigation.search.clone();
        input.update(cx, |state, cx| state.set_value(text, window, cx));
    }

    fn push_panel_recent(&mut self, raw: String) {
        let (_, text) = parse_panel_query(&raw);
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let entry = raw.trim().to_string();
        self.navigation.panel_recents.retain(|r| r != &entry);
        self.navigation.panel_recents.insert(0, entry);
        self.navigation.panel_recents.truncate(PANEL_RECENT_MAX);
    }

    /// 外部写回输入框并立即查询（devtools / 后续最近搜索入口共用）。
    pub fn search_panel_set_query(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.navigation.search_panel.as_mut() else {
            return;
        };
        panel.query = text.to_string();
        panel.v3.history_open = false;
        panel.debounce_at = None;
        let rm = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        let want = search_panel_should_expand(text, panel.scope, false, false, panel.v3.filters.is_active(), panel.v3.expanded);
        sync_search_panel_expand(&mut panel.v3, want, rm, Instant::now());
        let input = panel.input.clone();
        input.update(cx, |state, cx| state.set_value(text, window, cx));
        self.run_search_panel_query(cx);
    }

    fn panel_view_all_click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_view_all(window, cx);
    }
}

mod grid;
mod preview;
mod preview_extras;
mod render;
mod sources;
pub(crate) use sources::{SearchSourceRowPlacement, search_source_row_placement};
mod v3;

#[cfg(test)]
mod tests {
    // 不用 `use super::*`：会把 gpui_kit 的同名测试宏带进来，遮蔽标准 `#[test]`。
    use super::{flat_row_count, render::split_snippet};

    #[test]
    fn flat_rows_count_only_visible_hits() {
        // 底栏「在列表中筛选全部」不再占键盘行，空命中就是 0 行。
        assert_eq!(flat_row_count(0, 0), 0);
        assert_eq!(flat_row_count(2, 0), 2);
        assert_eq!(flat_row_count(2, 3), 5);
    }

    #[test]
    fn snippet_markers_split_into_clean_text_and_spans() {
        // 多个命中词、同一段内多次命中、无命中三种形态（偏移按 UTF-8 字节）。
        let (text, spans) = split_snippet("…前文 \u{1}海边落日\u{2} 中段 \u{1}海边\u{2} 后文…");
        assert_eq!(text, "…前文 海边落日 中段 海边 后文…");
        assert_eq!(spans, vec![(10, 22), (30, 36)]);
        // 命中词在摘要开头（无前文）。
        let (text, spans) = split_snippet("\u{1}设计\u{2}系统");
        assert_eq!(text, "设计系统");
        assert_eq!(spans, vec![(0, 6)]);
        // 没有标记时原样返回。
        let (text, spans) = split_snippet("普通摘要");
        assert_eq!(text, "普通摘要");
        assert!(spans.is_empty());
    }
}

#[cfg(test)]
#[path = "../../tests/unit/search_panel_external_tests.rs"]
mod panel_external_tests;
