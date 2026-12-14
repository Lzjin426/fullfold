//! Ctrl+K 全局搜索面板。
//!
//! - 一个输入框、分组单流：「标题命中」（图像与剪藏混合，时间倒序）、
//!   「正文命中」（文章正文，摘要+高亮+相关度排序），不做 tab；
//! - 前缀作用域：「图:」「集:」（兼容全角冒号），无前缀时搜两个空间；
//! - 键盘流：↑↓ 选择、Enter 打开、Esc 关闭；末行为「查看全部」；
//! - 「查看全部」把面板词落到就地过滤（条件芯片保留在同一空间时）；
//! - 正文命中点击后打开剪藏并定位到匹配位置；拼音联想属 P3，这里不造假控件。
//!
//! 查询走 `shared_backend` 的同步小查询（LIMIT 小、走索引），结果不写入主列表。

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use web_time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::component::input::{Enter, Escape, Input, InputEvent, InputState};
use gpui_kit::*;

use crate::api::{BodyHit, ItemKind, ItemSummary, ScopeFilter};
use crate::motion::{overlay_frame, Spring};
use crate::palette::{alpha_mul, RADIUS_DIALOG};
use crate::ui::metrics;
use crate::ui::widgets::*;
use crate::{AppSpace, AppView, NavSel};

/// 面板输入去抖；芯片点击等显式动作不等去抖。
pub const PANEL_DEBOUNCE_MS: u64 = 140;
/// 面板每组一次性最多取回的结果数；更多靠「查看全部」回到就地过滤。
const PANEL_LIMIT: usize = 40;
/// 每组最多展示的行数，保持面板安静紧凑。
pub const PANEL_GROUP_CAP: usize = 6;
/// 会话内最近搜索的保留条数。
const PANEL_RECENT_MAX: usize = 6;

/// 面板作用域：无前缀 / 图像 / 剪藏。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PanelScope {
    #[default]
    All,
    Images,
    Clips,
}

impl PanelScope {
    pub fn scope_filter(self) -> Option<ScopeFilter> {
        match self {
            PanelScope::All => None,
            PanelScope::Images => Some(ScopeFilter::Gallery),
            PanelScope::Clips => Some(ScopeFilter::Clips),
        }
    }

    pub fn label(self) -> Option<&'static str> {
        match self {
            PanelScope::All => None,
            PanelScope::Images => Some("图像"),
            PanelScope::Clips => Some("剪藏"),
        }
    }
}

/// 解析「图: / 集:」前缀（兼容全角冒号与首尾空白）。返回作用域与去掉前缀的词。
pub fn parse_panel_query(raw: &str) -> (PanelScope, &str) {
    let trimmed = raw.trim_start();
    for (prefix, scope) in [("图:", PanelScope::Images), ("图：", PanelScope::Images)] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return (scope, rest.trim());
        }
    }
    for (prefix, scope) in [("集:", PanelScope::Clips), ("集：", PanelScope::Clips)] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return (scope, rest.trim());
        }
    }
    (PanelScope::All, raw.trim())
}

/// 标题命中高亮：把查询按空白分词，返回忽略大小写匹配的字节区间（已合并重叠）。
pub fn title_highlight_spans(title: &str, query: &str) -> Vec<(usize, usize)> {
    let lower = title.to_lowercase();
    // 忽略大小写的匹配用同字节长度的 lower 视图；ASCII 逐字节小写，长度一致。
    let hay = if lower.len() == title.len() { lower.as_str() } else { title };
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for token in query.split_whitespace() {
        let token = token.to_lowercase();
        if token.is_empty() {
            continue;
        }
        let mut start = 0;
        while let Some(pos) = hay[start..].find(&token) {
            let begin = start + pos;
            let end = begin + token.len();
            spans.push((begin, end));
            start = end;
            if start >= hay.len() {
                break;
            }
        }
    }
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (b, e) in spans {
        match merged.last_mut() {
            Some((_, pe)) if b <= *pe => *pe = (*pe).max(e),
            _ => merged.push((b, e)),
        }
    }
    merged
}

/// 面板子状态。
pub struct SearchPanel {
    pub input: Entity<InputState>,
    /// 输入框原文（含前缀）。
    pub query: String,
    pub scope: PanelScope,
    /// 去前缀后的搜索词快照，渲染高亮用。
    pub text: String,
    /// 标题/元数据命中，时间倒序（图像与剪藏混合，行内图标区分）。
    pub title_hits: Vec<ItemSummary>,
    pub title_total: usize,
    /// 仅正文命中，相关度排序；`snippet` 内词用 `\u{1}`…`\u{2}` 标记。
    pub body_hits: Vec<BodyHit>,
    pub body_total: usize,
    /// 平铺选择下标：先标题行，再正文行，末位为「查看全部」。
    pub selected: usize,
    pub debounce_at: Option<Instant>,
    /// 最近一次真正执行查询时的去前缀词；渲染期间与新输入不一致视为「搜索中」。
    pub queried_text: String,
    pub error: Option<String>,
    pub anim: Spring,
    pub closing: bool,
    /// IME 组合态下按下的 Esc/Enter 已由 InputState 消费，按键层只清标记。
    pub ime_key_consumed: Rc<Cell<bool>>,
    pub _sub: Subscription,
}

/// 平铺行数（不含组标题）：命中行 + 末尾「查看全部」；无命中时为空。
pub fn flat_row_count(title: usize, body: usize) -> usize {
    let hits = title + body;
    if hits > 0 {
        hits + 1
    } else {
        0
    }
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
        self.body_hits.len().min(PANEL_GROUP_CAP)
    }

    /// 平铺行数（不含组标题）：按展示行数计算，键盘选择不会落到不可见行上。
    pub fn flat_rows(&self) -> usize {
        flat_row_count(self.title_shown(), self.body_shown())
    }

    pub fn hit_at(&self, flat: usize) -> Option<PanelHit<'_>> {
        let title = self.title_shown();
        if flat < title {
            return self.title_hits.get(flat).map(PanelHit::Title);
        }
        self.body_hits.get(flat - title).map(PanelHit::Body)
    }

    pub fn is_view_all_row(&self, flat: usize) -> bool {
        flat == self.title_shown() + self.body_shown() && self.flat_rows() > 0
    }
}

impl AppView {
    /// Ctrl+K 打开全局搜索面板；已有其他模态浮层时不抢焦点。
    pub fn open_search_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.navigation.search_panel.is_some() {
            return;
        }
        if self.modal.dialog.is_some()
            || self.window_controls.settings_tab.is_some()
            || self.welcome.is_some()
            || self.window_controls.shortcuts_open
            || self.reader.is_some()
            || self.modal.overlay.is_some()
        {
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("搜索图像与剪藏…（支持 图: / 集: 前缀）")
        });
        let sub = cx.subscribe_in(&input, window, {
            let input = input.clone();
            move |this, _, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    let next = input.read(cx).value().to_string();
                    if let Some(panel) = &mut this.navigation.search_panel {
                        if next != panel.query {
                            panel.query = next;
                            panel.debounce_at = Some(Instant::now());
                            cx.notify();
                        }
                    }
                }
            }
        });
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.navigation.search_panel = Some(SearchPanel {
            input: input.clone(),
            query: String::new(),
            scope: PanelScope::All,
            text: String::new(),
            title_hits: Vec::new(),
            title_total: 0,
            body_hits: Vec::new(),
            body_total: 0,
            selected: 0,
            debounce_at: None,
            queried_text: String::new(),
            error: None,
            anim,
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

    /// 开始关闭（走收场动画）；焦点还给主网格。
    pub fn close_search_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.navigation.search_panel else {
            return;
        };
        if !panel.closing {
            panel.closing = true;
            panel.anim.set(0.0);
        }
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    /// 每帧推进：收场衰减与输入去抖；返回是否仍需帧。
    pub fn tick_search_panel(&mut self, dt: f32, cx: &mut Context<Self>) -> bool {
        let Some(panel) = self.navigation.search_panel.as_mut() else {
            return false;
        };
        let mut active = panel.anim.step(dt);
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
        let Some(panel) = &mut self.navigation.search_panel else {
            return;
        };
        let (scope, text) = parse_panel_query(&panel.query);
        let text = text.trim().to_string();
        panel.scope = scope;
        panel.text = text.clone();
        panel.queried_text = text.clone();
        panel.selected = 0;
        panel.error = None;
        if text.is_empty() {
            panel.title_hits.clear();
            panel.title_total = 0;
            panel.body_hits.clear();
            panel.body_total = 0;
            cx.notify();
            return;
        }
        let backend = self.bg.shared_backend.lock().ok().and_then(|g| g.clone());
        let result: Result<_, String> = match backend {
            Some(b) => b
                .search_groups(&text, scope.scope_filter(), PANEL_LIMIT.min(PANEL_GROUP_CAP * 4))
                .map_err(|e| e.to_string()),
            None => Err("尚未打开储存库".to_string()),
        };
        let Some(panel) = &mut self.navigation.search_panel else {
            return;
        };
        match result {
            Ok(groups) => {
                panel.title_total = groups.title_total;
                panel.title_hits = groups.title_hits;
                panel.body_total = groups.body_total;
                panel.body_hits = groups.body_hits;
            }
            Err(e) => {
                panel.error = Some(e);
                panel.title_hits.clear();
                panel.title_total = 0;
                panel.body_hits.clear();
                panel.body_total = 0;
            }
        }
        if panel.selected >= panel.flat_rows() {
            panel.selected = panel.flat_rows().saturating_sub(1);
        }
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
        let cmd = mods.control || mods.platform;
        if key == "k" && cmd {
            self.close_search_panel(window, cx);
            return true;
        }
        if !matches!(key, "escape" | "enter" | "return" | "up" | "down") {
            return false;
        }
        let consumed = panel.ime_key_consumed.replace(false);
        let composing = panel.input.read(cx).is_composing();
        let closing = panel.closing;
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
            "escape" => self.close_search_panel(window, cx),
            "up" => self.move_search_panel_selection(-1, cx),
            "down" => self.move_search_panel_selection(1, cx),
            "enter" | "return" => self.activate_search_panel(window, cx),
            _ => {}
        }
        true
    }

    /// Enter / 点击「查看全部」以外的行。
    pub(crate) fn activate_search_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &self.navigation.search_panel else {
            return;
        };
        if panel.flat_rows() == 0 {
            return;
        }
        let flat = panel.selected.min(panel.flat_rows() - 1);
        if panel.is_view_all_row(flat) {
            self.panel_view_all(window, cx);
        } else {
            self.panel_open_hit(flat, window, cx);
        }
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
        self.push_panel_recent(raw);
        // 打开动作立即收起面板：避免收场动画期间键入漏进就地搜索框。
        self.navigation.search_panel = None;
        match hit {
            OwnedHit::Title(item) => {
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
        let (scope, text) = parse_panel_query(&panel.query);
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

    /// 最近搜索点击：写回输入框并立即查询。
    pub fn search_panel_set_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.navigation.search_panel.as_mut() else {
            return;
        };
        panel.query = text.to_string();
        panel.debounce_at = None;
        let input = panel.input.clone();
        input.update(cx, |state, cx| state.set_value(text, window, cx));
        self.run_search_panel_query(cx);
    }

    fn panel_view_all_click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_view_all(window, cx);
    }
}

mod render;
pub use render::split_snippet;

#[cfg(test)]
mod tests {
    // 不用 `use super::*`：会把 gpui_kit 的同名测试宏带进来，遮蔽标准 `#[test]`。
    use super::{
        flat_row_count, parse_panel_query, split_snippet, title_highlight_spans, PanelScope,
    };
    use crate::api::ScopeFilter;

    #[test]
    fn prefix_parses_scope_and_strips() {
        assert_eq!(parse_panel_query("图:猫"), (PanelScope::Images, "猫"));
        assert_eq!(parse_panel_query("集： 设计"), (PanelScope::Clips, "设计"));
        assert_eq!(parse_panel_query("  猫 "), (PanelScope::All, "猫"));
        assert_eq!(parse_panel_query("猫 图:"), (PanelScope::All, "猫 图:"));
        assert_eq!(parse_panel_query(""), (PanelScope::All, ""));
    }

    #[test]
    fn prefix_scope_maps_to_core_scope() {
        assert_eq!(PanelScope::All.scope_filter(), None);
        assert_eq!(PanelScope::Images.scope_filter(), Some(ScopeFilter::Gallery));
        assert_eq!(PanelScope::Clips.scope_filter(), Some(ScopeFilter::Clips));
    }

    #[test]
    fn highlight_spans_find_tokens_case_insensitive_and_merge() {
        let spans = title_highlight_spans("Sunset 海边 Sunset", "sunset 海");
        assert_eq!(spans, vec![(0, 6), (7, 10), (14, 20)]);
        // 重叠 tokens 合并。
        let spans = title_highlight_spans("abcde", "ab bc");
        assert_eq!(spans, vec![(0, 3)]);
        assert!(title_highlight_spans("标题", "").is_empty());
    }

    #[test]
    fn flat_rows_include_view_all_only_with_hits() {
        assert_eq!(flat_row_count(0, 0), 0);
        assert_eq!(flat_row_count(2, 0), 3);
        assert_eq!(flat_row_count(2, 3), 6);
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
