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
use std::time::{Duration, Instant};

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
use crate::{AppSpace, AppView};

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
        if self.search_panel.is_some() {
            return;
        }
        if self.dialog.is_some()
            || self.settings_tab.is_some()
            || self.welcome.is_some()
            || self.shortcuts_open
            || self.reader.is_some()
            || self.overlay.is_some()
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
                    if let Some(panel) = &mut this.search_panel {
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
        self.search_panel = Some(SearchPanel {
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
        self.pending_panel_open = None;
        self.pending_panel_find = None;
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        cx.notify();
    }

    /// 开始关闭（走收场动画）；焦点还给主网格。
    pub fn close_search_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.search_panel else {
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
        let Some(panel) = self.search_panel.as_mut() else {
            return false;
        };
        let mut active = panel.anim.step(dt);
        if panel.closing {
            if panel.anim.value < 0.02 {
                self.search_panel = None;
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
        let Some(panel) = &mut self.search_panel else {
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
            None => Err("尚未打开图库".to_string()),
        };
        let Some(panel) = &mut self.search_panel else {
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
        let Some(panel) = &mut self.search_panel else {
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
        let Some(panel) = &self.search_panel else {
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
        let Some(panel) = &self.search_panel else {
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
        let Some(panel) = &self.search_panel else {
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
        self.search_panel = None;
        match hit {
            OwnedHit::Title(item) => {
                let target = match item.kind {
                    ItemKind::Image => AppSpace::Gallery,
                    _ => AppSpace::Clips,
                };
                if target == self.space {
                    if let Some(ix) = self.items.iter().position(|i| i.id == item.id) {
                        self.selection = vec![self.items[ix].id.clone()];
                        self.anchor_ix = Some(ix);
                        self.load_selection();
                        self.open_any(ix, window, cx);
                        cx.notify();
                        return;
                    }
                    // 当前就地筛选里没有它：用面板词就地过滤一次，落地后按 id 打开。
                    if !text.is_empty() {
                        self.apply_inplace_search_text(&text, window, cx);
                    }
                    self.pending_panel_open = Some(item.id);
                    self.request_query(true);
                    cx.notify();
                    return;
                }
                if !text.is_empty() {
                    self.apply_inplace_search_text(&text, window, cx);
                }
                self.pending_panel_open = Some(item.id);
                self.set_space(target, window, cx);
                cx.notify();
            }
            OwnedHit::Body(body) => {
                // 正文命中只可能来自剪藏：打开该文章并把查询词交给阅读器定位。
                // 已在当前列表里就直接打开（对齐标题命中语义：不改变就地筛选）；
                // 不在（跨空间或被就地筛选排除）才落面板词再定位打开。
                self.pending_panel_find = Some(text.clone());
                if self.space == AppSpace::Clips {
                    if let Some(ix) = self.items.iter().position(|i| i.id == body.id) {
                        self.selection = vec![self.items[ix].id.clone()];
                        self.anchor_ix = Some(ix);
                        self.load_selection();
                        self.open_any(ix, window, cx);
                        cx.notify();
                        return;
                    }
                }
                if !text.is_empty() {
                    self.apply_inplace_search_text(&text, window, cx);
                }
                self.pending_panel_open = Some(body.id);
                if self.space != AppSpace::Clips {
                    self.set_space(AppSpace::Clips, window, cx);
                }
                self.request_query(true);
                cx.notify();
            }
        }
    }

    /// 「查看全部」：把面板词落到就地过滤。
    /// 同空间保留已选条件；跨空间按既有空间隔离语义重置条件（另见交付说明）。
    fn panel_view_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &self.search_panel else {
            return;
        };
        let (scope, text) = parse_panel_query(&panel.query);
        let text = text.trim().to_string();
        if text.is_empty() {
            self.close_search_panel(window, cx);
            return;
        }
        self.push_panel_recent(panel.query.clone());
        self.search_panel = None;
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
        self.search_open = true;
        self.apply_inplace_search_text(&text, window, cx);
        self.request_query(true);
        let fh = self.search.read(cx).focus_handle(cx);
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
        self.search_text = text.to_string();
        self.search_dirty_at = Some(Instant::now());
        let input = self.search.clone();
        input.update(cx, |state, cx| state.set_value(text, window, cx));
    }

    fn push_panel_recent(&mut self, raw: String) {
        let (_, text) = parse_panel_query(&raw);
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let entry = raw.trim().to_string();
        self.panel_recents.retain(|r| r != &entry);
        self.panel_recents.insert(0, entry);
        self.panel_recents.truncate(PANEL_RECENT_MAX);
    }

    /// 面板渲染：遮罩 + 居中浮层；None 表示未打开。
    pub fn render_search_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let p = self.palette;
        let panel = self.search_panel.as_ref()?;
        let prog = panel.anim.value.clamp(0.0, 1.0);
        let frame = overlay_frame(prog);
        // 空态判定与作用域芯片取「当前输入」的实时解析，不等去抖后的查询快照，避免闪回提示。
        let (scope, live_text) = parse_panel_query(&panel.query);
        let query_text = live_text.trim().to_string();
        let has_text = !query_text.is_empty();
        let rows = panel.flat_rows();
        let selected = panel.selected.min(rows.saturating_sub(1));
        let title_len = panel.title_shown();
        let body_len = panel.body_shown();
        let title_total = panel.title_total;
        let body_total = panel.body_total;
        // 全部词都短于 3 字时正文索引帮不上忙（trigram 下限），空态给出可读的原因。
        let only_short_tokens = query_text
            .split_whitespace()
            .all(|token| token.chars().count() < 3);
        let error = panel.error.clone();
        let recents = self.panel_recents.clone();
        let input = panel.input.clone();
        let ime = panel.ime_key_consumed.clone();
        let mut base_style = window.text_style();
        base_style.color = p.text;
        let accent = p.accent;
        let text_color = p.text;
        let width = 560.0f32.min((self.viewport_w - 48.0).max(320.0));
        let panel_left = ((self.viewport_w - width) * 0.5).max(12.0);
        let panel_top = 88.0 + frame.translate_y;
        let max_body_h = (self.viewport_h - 240.0).max(160.0);

        let mut body = v_flex().w_full().min_w(px(0.));

        if error.is_none() && !has_text {
            // 空态：会话内最近搜索；没有记录时给安静的两行提示。
            if recents.is_empty() {
                body = body
                    .child(
                        div()
                            .px(px(16.))
                            .pt(px(10.))
                            .text_size(px(12.5))
                            .text_color(p.text_secondary)
                            .child("输入关键词，搜索标题与正文。"),
                    )
                    .child(
                        div()
                            .px(px(16.))
                            .pt(px(4.))
                            .pb(px(12.))
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child("前缀「图:」只看图像，「集:」只看剪藏。"),
                    );
            } else {
                body = body.child(group_header("最近搜索", None, &p));
                for (ix, recent) in recents.iter().enumerate() {
                    let key = format!("sp:recent:{ix}");
                    let hover = self.hover_value(&key);
                    let value = recent.clone();
                    body = body.child(
                        h_flex()
                            .id(key.clone())
                            .mx(px(6.))
                            .px(px(10.))
                            .h(px(32.))
                            .gap(px(10.))
                            .rounded(px(8.))
                            .bg(alpha_mul(p.hover, hover))
                            .items_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::Search, 13., p.text_tertiary))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .text_size(px(12.5))
                                    .text_color(p.text_secondary)
                                    .text_ellipsis()
                                    .child(recent.clone()),
                            )
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(&key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.search_panel_set_query(&value, window, cx);
                            })),
                    );
                }
                body = body.child(div().h(px(8.)));
            }
        } else if error.is_none() && query_text != panel.queried_text {
            body = body.child(
                div()
                    .px(px(16.))
                    .py(px(12.))
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child("搜索中…"),
            );
        } else if error.is_none() && title_len + body_len == 0 {
            body = body
                .child(
                    div()
                        .px(px(16.))
                        .pt(px(14.))
                        .text_size(px(13.))
                        .text_color(p.text_secondary)
                        .child(format!("没有找到“{query_text}”")),
                )
                .child(
                    div()
                        .px(px(16.))
                        .pt(px(4.))
                        .pb(px(14.))
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .child(if only_short_tokens {
                            "正文搜索需要 3 个字以上；标题、标签与备注仍可搜。"
                        } else {
                            "换个关键词；已有条件条上的筛选也会影响就地结果。"
                        }),
                );
        } else if let Some(err) = &error {
            body = body.child(
                div()
                    .px(px(16.))
                    .py(px(14.))
                    .text_size(px(12.5))
                    .text_color(p.text_secondary)
                    .child(format!("搜索暂不可用：{err}")),
            );
        } else {
            let mut flat = 0usize;
            if title_len > 0 {
                body = body.child(group_header("标题命中", Some(title_total), &p));
                for (ix, item) in panel.title_hits.iter().take(title_len).enumerate() {
                    let row = panel_row(
                        &p,
                        &base_style,
                        &format!("sp:hit:{ix}"),
                        item,
                        &query_text,
                        selected == flat,
                        accent,
                        text_color,
                    );
                    let row = row.on_hover(cx.listener({
                        let key = format!("sp:hit:{ix}");
                        move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }
                    }));
                    let flat_hit = flat;
                    let row = row.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.panel_open_hit(flat_hit, window, cx);
                    }));
                    body = body.child(row);
                    flat += 1;
                }
            }
            if body_len > 0 {
                body = body.child(group_header("正文命中", Some(body_total), &p));
                for (ix, hit) in panel.body_hits.iter().take(body_len).enumerate() {
                    let flat_hit = flat;
                    let row = panel_body_row(
                        &p,
                        &base_style,
                        &format!("sp:body:{ix}"),
                        hit,
                        selected == flat_hit,
                        accent,
                        text_color,
                    );
                    let row = row.on_hover(cx.listener({
                        let key = format!("sp:body:{ix}");
                        move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }
                    }));
                    let row = row.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.panel_open_hit(flat_hit, window, cx);
                    }));
                    body = body.child(row);
                    flat += 1;
                }
            }
            // 末行「查看全部」：落到就地过滤。
            {
                let key = "sp:view-all".to_string();
                let hover = self.hover_value(&key);
                let is_sel = selected == title_len + body_len;
                let dest = match scope {
                    PanelScope::All => "在当前位置筛选",
                    PanelScope::Images => "切到图像就地筛选",
                    PanelScope::Clips => "切到剪藏就地筛选",
                };
                body = body.child(div().mx(px(6.)).my(px(3.)).h(px(1.)).bg(p.divider));
                body = body.child(
                    h_flex()
                        .id(key.clone())
                        .mx(px(6.))
                        .px(px(10.))
                        .h(px(34.))
                        .gap(px(10.))
                        .rounded(px(8.))
                        .bg(if is_sel {
                            alpha_mul(p.hover, 1.0)
                        } else {
                            alpha_mul(p.hover, hover)
                        })
                        .items_center()
                        .cursor_pointer()
                        .child(icon_el(IconName::ListFilter, 13., p.text_secondary))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.5))
                                .text_color(p.text_secondary)
                                .text_ellipsis()
                                .child("查看全部结果"),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .child(dest),
                        )
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target("sp:view-all", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.panel_view_all_click(window, cx);
                        })),
                );
                body = body.child(div().h(px(6.)));
            }
        }

        // 输入行。
        let scope_chip = scope.label().map(|label| {
            div()
                .flex_shrink_0()
                .px(px(7.))
                .h(px(18.))
                .rounded(px(9.))
                .bg(p.accent_soft)
                .flex()
                .items_center()
                .text_size(px(10.5))
                .text_color(p.accent)
                .child(label)
        });
        let header = h_flex()
            .h(px(50.))
            .px(px(14.))
            .gap(px(10.))
            .items_center()
            .border_b_1()
            .border_color(alpha_mul(p.divider, 0.7))
            .child(icon_el(IconName::Search, 15., p.accent))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .flex()
                    .items_center()
                    .child(Input::new(&input).appearance(false)),
            )
            .children(scope_chip)
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(5.))
                    .h(px(18.))
                    .rounded(px(4.))
                    .bg(p.subtle)
                    .flex()
                    .items_center()
                    .text_size(px(10.))
                    .text_color(p.text_tertiary)
                    .child("Esc"),
            );

        let footer = h_flex()
            .h(px(30.))
            .px(px(14.))
            .gap(px(12.))
            .items_center()
            .border_t_1()
            .border_color(alpha_mul(p.divider, 0.7))
            .text_size(px(10.5))
            .text_color(p.text_tertiary)
            .child("↑↓ 选择")
            .child("Enter 打开")
            .child("图: / 集: 限定空间");

        let shell = v_flex()
            .absolute()
            .left(px(panel_left))
            .top(px(panel_top))
            .w(px(width))
            .max_h(px((self.viewport_h - 96.0).max(220.0)))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .opacity(frame.alpha)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .capture_action::<Escape>({
                let input = input.clone();
                let consumed = ime.clone();
                move |_, _, cx| {
                    if input.read(cx).is_composing() {
                        consumed.set(true);
                    }
                }
            })
            .capture_action::<Enter>({
                let input = input.clone();
                let consumed = ime.clone();
                move |_, _, cx| {
                    if input.read(cx).is_composing() {
                        consumed.set(true);
                    }
                }
            })
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.handle_search_panel_key(ev, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(header)
            .child(
                v_flex()
                    .w_full()
                    .max_h(px(max_body_h))
                    .overflow_y_scrollbar()
                    .child(body),
            )
            .child(footer);

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .bg(hsla(0., 0., 0., if p.is_dark { 0.44 } else { 0.20 } * prog))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.close_search_panel(window, cx);
                    }),
                )
                .child(shell),
        )
    }

    /// 最近搜索点击：写回输入框并立即查询。
    pub fn search_panel_set_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.search_panel.as_mut() else {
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

fn group_header(label: &str, count: Option<usize>, p: &crate::palette::Palette) -> Div {
    let mut row = h_flex()
        .h(px(26.))
        .px(px(16.))
        .gap(px(6.))
        .items_center()
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_tertiary)
        .child(label.to_string());
    if let Some(count) = count {
        row = row.child(format!("· {count}"));
    }
    row
}

#[allow(clippy::too_many_arguments)]
fn panel_row(
    p: &crate::palette::Palette,
    base_style: &TextStyle,
    id: &str,
    item: &ItemSummary,
    query: &str,
    selected: bool,
    accent: Hsla,
    text_color: Hsla,
) -> Stateful<Div> {
    let is_image = item.kind == ItemKind::Image;
    let icon = if is_image {
        IconName::Images
    } else {
        IconName::BookOpen
    };
    let spans = title_highlight_spans(&item.title, query);
    let highlights = spans.into_iter().map(|(b, e)| {
        (
            b..e,
            HighlightStyle {
                color: Some(accent),
                font_weight: Some(FontWeight::MEDIUM),
                ..Default::default()
            },
        )
    });
    let title = StyledText::new(item.title.clone())
        .with_default_highlights(base_style, highlights);
    let meta = if is_image {
        format!("{}×{}", item.width, item.height)
    } else {
        crate::site_name(item.source_url.as_deref()).unwrap_or_default()
    };
    h_flex()
        .id(id.to_string())
        .mx(px(6.))
        .px(px(10.))
        .h(px(34.))
        .gap(px(10.))
        .rounded(px(8.))
        .bg(if selected {
            alpha_mul(p.hover, 1.0)
        } else {
            crate::palette::transparent()
        })
        .items_center()
        .cursor_pointer()
        .child(icon_el(
            icon,
            13.,
            if selected { p.accent } else { p.text_tertiary },
        ))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .overflow_hidden()
                .text_size(px(12.5))
                .text_color(text_color)
                .line_height(relative(metrics::LH_BODY))
                .text_ellipsis()
                .child(title),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(10.5))
                .text_color(p.text_tertiary)
                .child(meta),
        )
}

/// 拆正文摘要：返回去掉标记的文本与命中词的字节区间。
pub fn split_snippet(snippet: &str) -> (String, Vec<(usize, usize)>) {
    let mut text = String::with_capacity(snippet.len());
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for piece in snippet.split('\u{1}') {
        if let Some(end) = piece.find('\u{2}') {
            let start = text.len();
            text.push_str(&piece[..end]);
            spans.push((start, text.len()));
            text.push_str(&piece[end + '\u{2}'.len_utf8()..]);
        } else {
            text.push_str(piece);
        }
    }
    (text, spans)
}

/// 正文命中行：标题 + 摘要（命中词描色打底），点击打开文章并定位。
fn panel_body_row(
    p: &crate::palette::Palette,
    base_style: &TextStyle,
    id: &str,
    hit: &BodyHit,
    selected: bool,
    accent: Hsla,
    text_color: Hsla,
) -> Stateful<Div> {
    let title_style = TextStyle {
        color: text_color,
        ..base_style.clone()
    };
    let title = StyledText::new(hit.title.clone()).with_default_highlights(&title_style, []);
    let (snippet, spans) = split_snippet(&hit.snippet);
    let mut snippet_style = TextStyle {
        color: p.text_secondary,
        ..base_style.clone()
    };
    snippet_style.font_size = px(11.5).into();
    let highlights = spans.into_iter().map(|(b, e)| {
        (
            b..e,
            HighlightStyle {
                color: Some(p.text),
                background_color: Some(alpha_mul(accent, 0.16)),
                font_weight: Some(FontWeight::MEDIUM),
                ..Default::default()
            },
        )
    });
    let snippet = StyledText::new(snippet).with_default_highlights(&snippet_style, highlights);
    v_flex()
        .id(id.to_string())
        .mx(px(6.))
        .px(px(10.))
        .py(px(6.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(if selected {
            alpha_mul(p.hover, 1.0)
        } else {
            crate::palette::transparent()
        })
        .cursor_pointer()
        .child(
            h_flex()
                .gap(px(10.))
                .items_center()
                .child(icon_el(
                    IconName::BookOpen,
                    13.,
                    if selected { p.accent } else { p.text_tertiary },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .text_size(px(12.5))
                        .text_color(text_color)
                        .line_height(relative(metrics::LH_BODY))
                        .text_ellipsis()
                        .child(title),
                ),
        )
        .child(
            div()
                .pl(px(23.))
                .w_full()
                .min_w(px(0.))
                .overflow_hidden()
                .text_size(px(11.5))
                .text_color(p.text_secondary)
                .line_height(relative(1.45))
                .line_clamp(2)
                .child(snippet),
        )
}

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
