//! 纯净阅读页内查找（⌘/Ctrl+F）：悬浮查找条 + 正文命中高亮 + 滚动定位。
//!
//! 查找命中只作为视图层叠加画在现有划词高亮之上（`sync_clip_highlights` 统一
//! 合并两种 RangeHighlight），不写回条目数据；关闭查找条即恢复原样。

use super::*;

use gpui_kit::component::input::{Enter, Escape};

/// 查找条悬浮位置：顶栏（52px）下方 8px，距阅读区右缘 16px（对齐最终运行时 `.findline{top:60px}`）。
const FIND_BAR_TOP: f32 = 60.0;
const FIND_BAR_RIGHT: f32 = 16.0;
const FIND_BAR_W: f32 = 332.0;
const FIND_BAR_H: f32 = 36.0;
/// 窄于此宽度（含信息栏并排展开后的 300 下限）时右边距收窄、条宽跟着压。
const FIND_NARROW_PANE_W: f32 = 360.0;
const FIND_NARROW_RIGHT: f32 = 8.0;
/// 查找条最窄宽度：仍放得下搜索图标 + 输入框 + 命中计数 + 两个导航按钮。
const FIND_BAR_MIN_W: f32 = 220.0;

/// 查找条几何：(宽度, 右边距)。
///
/// 宽窗保持 332 / 16；窄窗把右边距收到 8，宽度按可用空间收紧。
/// 在阅读面板最小宽 300（见 `reader_find_pane_width`）以上恒满足
/// `width + right * 2 <= pane_w`，左缘绝不被面板裁切。
pub(crate) fn reader_find_bar_layout(pane_w: f32) -> (f32, f32) {
    let right = if pane_w < FIND_NARROW_PANE_W {
        FIND_NARROW_RIGHT
    } else {
        FIND_BAR_RIGHT
    };
    let width = FIND_BAR_W.min(pane_w - right * 2.0).max(FIND_BAR_MIN_W);
    (width, right)
}

/// 快照模式查找条浮层在原生 WebView 上的裁剪挖洞矩形（窗口逻辑坐标）：
/// 查找条悬浮在阅读区顶栏下方 8px、距右缘 16px（窄窗收紧），挖洞恰好覆盖条本身，
/// 让 GPUI 浮层不被原生子窗口盖住，页面其余区域保持原位显示。
pub(crate) fn snapshot_find_clip_excludes(
    host: (f32, f32, f32, f32),
    find_open: bool,
) -> Vec<(f64, f64, f64, f64)> {
    if !find_open {
        return Vec::new();
    }
    let (x, y, w, h) = host;
    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() || w < 2.0 || h < 2.0 {
        return Vec::new();
    }
    let (bar_w, bar_right) = reader_find_bar_layout(w);
    let bar_top = FIND_BAR_TOP - crate::ui::reader_pane::header_layout::READER_HEADER_H;
    let left = (x + w - bar_right - bar_w).clamp(x, x + w);
    let right = (x + w - bar_right).clamp(x, x + w);
    let top = (y + bar_top).clamp(y, y + h);
    let bottom = (y + bar_top + FIND_BAR_H).clamp(y, y + h);
    if right > left && bottom > top {
        vec![
            (left as f64, top as f64, (right - left) as f64, (bottom - top) as f64),
        ]
    } else {
        Vec::new()
    }
}

/// 阅读面板的实时宽度（与 `window_render` 的三栏 flex 布局同源）：
/// 扣掉侧栏 / 剪藏列表 / 信息栏后的剩余宽度，但不低于面板自身 min_w——
/// 信息栏并排展开时为 300，否则 360（`pane.rs` 的 `min_w`）。
/// 不能用 `reader_pane_base_width`：它的 `pane_width` 兜底把下限钳在 360，
/// 会把信息栏展开后的 300 窄窗算宽 60px，查找条左缘因此仍被裁切。
pub(crate) fn reader_find_pane_width(
    viewport_w: f32,
    sidebar: f32,
    feed: f32,
    inspector: f32,
) -> f32 {
    let min_w = if inspector > 0.5 { 300.0 } else { 360.0 };
    (viewport_w - sidebar - feed - inspector).max(min_w)
}

/// 次级命中底色：柔和琥珀，只做定位提示。
pub(crate) fn find_soft_hsla(is_dark: bool) -> Hsla {
    let mut color: Hsla = rgb(0xFACC15).into();
    color.a = if is_dark { 0.26 } else { 0.30 };
    color
}

/// 当前激活命中：更饱和的橙色，深浅主题下都压得住次级底色。
pub(crate) fn find_active_hsla(is_dark: bool) -> Hsla {
    let mut color: Hsla = rgb(0xF97316).into();
    color.a = if is_dark { 0.56 } else { 0.50 };
    color
}

/// 单字符大小写不敏感比较：只认单字符小写展开，避免多字符展开（如 İ）错位。
fn char_eq_ignore_case(a: char, b: char) -> bool {
    if a == b {
        return true;
    }
    let mut la = a.to_lowercase();
    let mut lb = b.to_lowercase();
    matches!(
        (la.next(), la.next(), lb.next(), lb.next()),
        (Some(x), None, Some(y), None) if x == y
    )
}

/// 在正文渲染串里找出全部命中（英文大小写不敏感）。
///
/// 逐字符推进，返回的区间天然落在 UTF-8 字符边界上，绝不会切进多字节字符内部；
/// 命中后跳过本段，避免重叠命中重复计数（如 "aaa" 里找 "aa" 只算 1 处）。
pub(crate) fn find_all_matches(hay: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let query = query.trim();
    if query.is_empty() || hay.is_empty() {
        return Vec::new();
    }
    let needle: Vec<char> = query.chars().collect();
    let mut out = Vec::new();
    let mut iter = hay.char_indices().peekable();
    while let Some((start, _)) = iter.next() {
        let mut end = start;
        let mut matched = true;
        let mut cursor = hay[start..].char_indices();
        for want in &needle {
            match cursor.next() {
                Some((off, ch)) if char_eq_ignore_case(*want, ch) => {
                    end = start + off + ch.len_utf8();
                }
                _ => {
                    matched = false;
                    break;
                }
            }
        }
        if matched {
            out.push(start..end);
            while let Some(&(pos, _)) = iter.peek() {
                if pos < end {
                    iter.next();
                } else {
                    break;
                }
            }
        }
    }
    out
}

/// 上一条 / 下一条：首尾循环；无命中返回 0。
pub(crate) fn find_cycle(active: usize, total: usize, delta: i32) -> usize {
    if total == 0 {
        return 0;
    }
    let total_i = total as i64;
    let cur = active.min(total - 1) as i64;
    (((cur + delta as i64) % total_i + total_i) % total_i) as usize
}

/// 判断一次「打开文章」是否需要清空页内查找：换文章才清，同一篇重贴保留。
pub(crate) fn find_closes_on_open(current: Option<&ItemId>, next: &ItemId) -> bool {
    current.is_some_and(|cur| cur != next)
}

/// 页内查找的运行数据（纯状态，可单测）：关键词、激活下标与当前命中区间。
#[derive(Clone, Debug, Default)]
pub(crate) struct FindRun {
    pub(crate) query: String,
    pub(crate) active: usize,
    pub(crate) matches: Vec<std::ops::Range<usize>>,
    /// 快照页内查找由 WebView 内部计数：Some(total) 时覆盖 `matches.len()`。
    pub(crate) external_total: Option<usize>,
}

impl FindRun {
    pub(crate) fn has_query(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// 输入变化：回到第 1 条并清空旧命中，等下一次同步按新词重算。
    pub(crate) fn set_query(&mut self, query: String) {
        if self.query == query {
            return;
        }
        self.query = query;
        self.active = 0;
        self.matches.clear();
        self.external_total = None;
    }

    /// 用最新渲染文本的命中替换旧集合，并把激活下标夹回有效范围。
    pub(crate) fn set_matches(&mut self, matches: Vec<std::ops::Range<usize>>) {
        self.matches = matches;
        self.external_total = None;
        self.active = self.active.min(self.matches.len().saturating_sub(1));
    }

    /// 快照页回报：清空本地区间，改用页面统计的总数与激活下标。
    pub(crate) fn set_snapshot_matches(&mut self, total: usize, active: usize) {
        self.matches.clear();
        self.external_total = Some(total);
        self.active = if total == 0 {
            0
        } else {
            active.min(total - 1)
        };
    }

    /// 当前命中总数：快照取页面回报，纯净阅读取本地区间数。
    pub(crate) fn total(&self) -> usize {
        self.external_total.unwrap_or(self.matches.len())
    }

    pub(crate) fn step(&mut self, delta: i32) {
        self.active = find_cycle(self.active, self.matches.len(), delta);
    }

    /// 纯净阅读 ↔ 网页快照切换：保留关键词与输入框，清掉上一呈现的命中与计数，
    /// 由目标呈现重新计算（本地正文重算或快照页面回报）。
    pub(crate) fn reset_for_view_switch(&mut self) {
        self.matches.clear();
        self.external_total = None;
        self.active = 0;
    }

    /// 计数文案：`2 / 14`；输入非空但 0 命中显示「无匹配」；空词不显示。
    pub(crate) fn count_label(&self) -> Option<String> {
        if !self.has_query() {
            return None;
        }
        let total = self.total();
        if total == 0 {
            return Some(crate::i18n::t("无匹配").to_string());
        }
        let current = self.active.min(total - 1) + 1;
        Some(format!("{current} / {total}"))
    }
}

/// 查找条 UI 状态：输入框实体 + 运行数据；`open=false` 时视为关闭。
#[derive(Default)]
pub(crate) struct ReaderFind {
    pub(crate) open: bool,
    pub(crate) input: Option<Entity<InputState>>,
    /// 订阅句柄只为存活而持有（drop 即退订），不直接读取。
    pub(crate) _sub: Option<Subscription>,
    /// 输入实体观察句柄：逐键 / 输入法组字 / 程序化赋值都会通知实体，
    /// 不依赖可能缺失的 `InputEvent::Change`。
    pub(crate) _obs: Option<Subscription>,
    pub(crate) run: FindRun,
    /// 输入框是否聚焦（决定主快捷键处理器是否让键）。
    pub(crate) focused: bool,
    /// 本次 Esc/Enter 是否属于输入法组字（action capture 阶段记标记，
    /// key_down 阶段只消费标记）：与弹窗输入框同一套已验证做法。
    pub(crate) ime_key_consumed: std::rc::Rc<std::cell::Cell<bool>>,
}

impl ReaderFind {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
}

impl ClipReaderState {
    /// 切文章 / 切空间时调用：关闭并清空页内查找（纯净阅读 ↔ 快照切换保留查找）。
    /// 返回是否确有查找条在开（调用方据此决定是否刷新高亮）。
    pub(crate) fn dismiss_find(&mut self) -> bool {
        let had = self.find.open;
        self.find.reset();
        had
    }
}

impl AppView {
    /// 页内查找在「剪藏空间 + 已打开文章」下接管 ⌘/Ctrl+F：纯净阅读搜正文，
    /// 网页快照由内嵌 WebView 在页面 DOM 内查找（无内嵌能力的平台不提供）。
    pub(crate) fn reader_find_available(&self) -> bool {
        self.space == crate::AppSpace::Clips
            && self.clip_reader.as_ref().is_some_and(|clip| {
                clip.item
                    .as_ref()
                    .is_some_and(|item| item.kind == ItemKind::Article)
                    && (clip.view_mode == ReaderViewMode::Clean
                        || crate::snapshot_webview::supported())
            })
    }

    fn focus_reader_find_input(&mut self, select_all: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.find.input.clone())
        else {
            return;
        };
        let handle = input.read(cx).focus_handle(cx);
        handle.focus(window, cx);
        if select_all {
            input.update(cx, |state, cx| state.select_all(window, cx));
        }
        cx.notify();
    }

    /// ⌘/Ctrl+F：打开查找条并聚焦输入框；已打开则重新聚焦并全选，方便直接改词。
    pub(crate) fn open_reader_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.reader_find_available() {
            return;
        }
        if self
            .clip_reader
            .as_ref()
            .is_some_and(|clip| clip.find.open && clip.find.input.is_some())
        {
            self.focus_reader_find_input(true, window, cx);
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("在文章中查找")));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::Focus => {
                if let Some(clip) = &mut this.clip_reader {
                    clip.find.focused = true;
                }
                cx.notify();
            }
            InputEvent::Blur => {
                if let Some(clip) = &mut this.clip_reader {
                    clip.find.focused = false;
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                // Enter 的输入法分流在查找条 action capture 阶段完成，
                // 非组字态由主键盘处理器跳命中；这里不重复处理。
            }
            InputEvent::Change => {
                // 文本变化以实体观察为准（部分输入路径不派发 Change）。
            }
        });
        // 观察输入实体而不是只订阅 Change：逐键、输入法组字与程序化赋值都能
        // 实时驱动命中重算（速查卡搜索同款做法）。
        let obs = cx.observe(&input, |this, ent, cx| {
            let text = ent.read(cx).value().to_string();
            this.reader_find_input_changed(text, cx);
        });
        if let Some(clip) = &mut self.clip_reader {
            // 浮层互斥：排版弹层与归档确认气泡占据同一角落，打开查找条前先收起。
            clip.typography_open = false;
            clip.archive_confirm_open = false;
            clip.find = ReaderFind {
                open: true,
                input: Some(input),
                _sub: Some(sub),
                _obs: Some(obs),
                ..Default::default()
            };
        }
        self.dismiss_transient_overlays();
        self.focus_reader_find_input(false, window, cx);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// ⌘/Ctrl+F 在输入框未聚焦时也要能落回输入框。
    pub(crate) fn refocus_reader_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_reader_find_input(true, window, cx);
    }

    fn dismiss_reader_find(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self
            .clip_reader
            .as_mut()
            .map(ClipReaderState::dismiss_find)
            .unwrap_or(false);
        if !had {
            return false;
        }
        self.snapshot_webview.clear_find();
        self.hover_intent.reset();
        self.sync_clip_highlights(cx);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        true
    }

    /// Esc / ×：关闭查找条并把焦点归还主窗口（快捷键恢复可用）。
    pub(crate) fn close_reader_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dismiss_reader_find(cx) {
            return;
        }
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    /// 切文章 / 切空间 / 进快照的静默关闭：不抢焦点、不弹提示。
    pub(crate) fn close_reader_find_silent(&mut self, cx: &mut Context<Self>) {
        if self.dismiss_reader_find(cx) {
            cx.notify();
        }
    }

    pub(super) fn reader_find_input_changed(&mut self, text: String, cx: &mut Context<Self>) {
        let changed = self
            .clip_reader
            .as_ref()
            .is_some_and(|clip| clip.find.open && clip.find.run.query != text);
        if !changed {
            return;
        }
        if let Some(find) = self.clip_reader.as_mut().map(|clip| &mut clip.find) {
            find.run.set_query(text);
        }
        let snapshot_query = self.clip_reader.as_ref().and_then(|clip| {
            (clip.view_mode == ReaderViewMode::Snapshot && clip.find.open)
                .then(|| clip.find.run.query.clone())
        });
        if let Some(query) = snapshot_query {
            self.snapshot_webview.sync_find(true, &query);
        }
        self.sync_clip_highlights(cx);
        self.reveal_find_active(cx);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 上一条 / 下一条（delta = -1 / 1），首尾循环并滚动到对应正文块。
    pub(crate) fn reader_find_step(&mut self, delta: i32, cx: &mut Context<Self>) {
        let snapshot_ready = self.clip_reader.as_ref().is_some_and(|clip| {
            clip.view_mode == ReaderViewMode::Snapshot
                && clip.find.open
                && clip.find.run.has_query()
        });
        if snapshot_ready {
            // 快照页自己维护命中列表并循环；页面回报激活下标后更新计数。
            self.snapshot_webview.step_find(delta);
            return;
        }
        let ready = self
            .clip_reader
            .as_ref()
            .is_some_and(|clip| clip.find.open && clip.find.run.total() > 0);
        if !ready {
            return;
        }
        if let Some(find) = self.clip_reader.as_mut().map(|clip| &mut clip.find) {
            find.run.step(delta);
        }
        self.sync_clip_highlights(cx);
        self.reveal_find_active(cx);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 把当前激活命中滚进视口；TextView 自带的 reveal 会处理自身滚动容器偏移。
    pub(super) fn reveal_find_active(&mut self, cx: &mut Context<Self>) {
        let Some(clip) = &self.clip_reader else {
            return;
        };
        let Some(range) = clip.find.run.matches.get(clip.find.run.active).cloned() else {
            return;
        };
        let Some(tv) = clip.tv_state.clone() else {
            return;
        };
        tv.update(cx, |state, cx| {
            if range.end <= state.rendered_text().len() {
                let _ = state.reveal_range(range, cx);
            }
        });
    }

    /// 正文解析就绪后的补定位：查找条开着就重新对齐当前命中。
    pub(super) fn reveal_find_if_open(&mut self, cx: &mut Context<Self>) {
        if self
            .clip_reader
            .as_ref()
            .is_some_and(|clip| clip.find.open && !clip.find.run.matches.is_empty())
        {
            self.reveal_find_active(cx);
        }
    }

    /// devtools / E2E：打开查找条并直接填入查询词（跳过真实键入）。
    pub(crate) fn open_reader_find_with_query(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.reader_find_available() {
            return;
        }
        self.open_reader_find(window, cx);
        let Some(input) = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.find.input.clone())
        else {
            return;
        };
        input.update(cx, |state, cx| state.set_value(query, window, cx));
        self.reader_find_input_changed(query.to_string(), cx);
    }

    fn find_nav_btn(
        &self,
        id: &'static str,
        icon: IconName,
        delta: i32,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = if enabled { self.hover_value(id) } else { 0.0 };
        let fg = if enabled {
            p.text_secondary
        } else {
            alpha_mul(p.text_tertiary, 0.45)
        };
        let mut btn = div()
            .id(id)
            .w(px(24.))
            .h(px(24.))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CHIP))
            .bg(if hover > 0.001 {
                alpha_mul(p.hover, hover)
            } else {
                transparent()
            })
            .flex()
            .items_center()
            .justify_center()
            .child(icon_el(icon, 15., fg));
        if enabled {
            btn = btn
                .cursor_pointer()
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(id, if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("reader-find", id);
                    } else {
                        this.tip_leave("reader-find", id);
                    }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("reader-find", id);
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.reader_find_step(delta, cx);
                    // 点箭头不丢输入焦点：继续键入即可改词。
                    this.refocus_reader_find(window, cx);
                }));
        }
        btn
    }

    /// 悬浮查找条：搜索图标 + 输入框 + 命中计数 + 上/下一条 + 关闭。
    /// 随文边注在查找打开期间暂时让位（正文留白不变），查找条始终不被卡片遮挡。
    pub(super) fn render_reader_find_bar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette;
        let clip = self.clip_reader.as_ref()?;
        // 异步切条目 / 加载失败后可能留下半截状态：当前已不是「已打开文章」时
        // 一律不渲染，绝不把查找条挂在图片、视频或错误页上。
        if !clip.find.open || !self.reader_find_available() {
            return None;
        }
        // 纯净阅读与网页快照共用阅读区右上角悬浮位置；快照由原生 WebView 裁剪区挖洞让位。
        let input = clip.find.input.clone()?;
        let count_label = clip.find.run.count_label();
        let active_tip = self.active_tip();
        let tip: Option<String> = if active_tip.is("rfind:prev") {
            Some(crate::i18n::tf(
                "上一条（{k}）",
                &[("k", crate::ui::shortcuts::fixed_chord_label("shift+enter"))],
            ))
        } else if active_tip.is("rfind:next") {
            Some(crate::i18n::tf(
                "下一条（{k}）",
                &[("k", crate::ui::shortcuts::fixed_chord_label("enter"))],
            ))
        } else if active_tip.is("rfind:close") {
            Some(crate::i18n::t("关闭（Esc）").to_string())
        } else {
            None
        };
        let total = clip.find.run.total();
        let enabled = total > 0;
        let ime_consumed = clip.find.ime_key_consumed.clone();
        // 窄窗（信息栏并排展开时阅读区可窄至 300）按实时面板宽度收紧，左缘零裁切。
        let sidebar = if self.clip_focus_mode {
            0.0
        } else {
            self.chrome.sidebar_spring.value.max(0.0)
        };
        let feed = if self.clip_focus_mode {
            0.0
        } else {
            self.collection.content_w
        };
        let pane_w = reader_find_pane_width(
            self.viewport_w,
            sidebar,
            feed,
            self.chrome.inspector_spring.value.max(0.0),
        );
        let (bar_w, bar_right) = reader_find_bar_layout(pane_w);

        let prev = self.find_nav_btn("rfind:prev", IconName::ChevronUp, -1, enabled, cx);
        let next = self.find_nav_btn("rfind:next", IconName::ChevronDown, 1, enabled, cx);

        let close_hover = self.hover_value("rfind:close");
        let close = div()
            .id("rfind:close")
            .w(px(24.))
            .h(px(24.))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CHIP))
            .bg(if close_hover > 0.001 {
                alpha_mul(p.hover, close_hover)
            } else {
                transparent()
            })
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(IconName::X, 14., p.text_secondary))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("rfind:close", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("reader-find", "rfind:close");
                } else {
                    this.tip_leave("reader-find", "rfind:close");
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("reader-find", "rfind:close");
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_reader_find(window, cx);
            }));

        let mut bar = h_flex().id("rfind:bar");
        bar = bar
            .absolute()
            .top(px(FIND_BAR_TOP))
            .right(px(bar_right))
            .w(px(bar_w))
            .h(px(FIND_BAR_H));
        bar = bar
            .pl(px(10.))
            .pr(px(5.))
            .gap(px(2.))
            .items_center()
            .rounded(px(11.))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(pill_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, window, cx| {
                // 点查找条空白处聚焦回输入框，滚轮与点击都不穿透到正文。
                cx.stop_propagation();
                this.focus_reader_find_input(false, window, cx);
            }))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            // GPUI 先派发 KeyBinding Action，再派发 capture_key_down：输入框组字态
            // 下的 Esc 会先被 InputState unmark，到 key_down 时 is_composing 已变 false。
            // 因此在 action capture 阶段先记下「本次 Esc/Enter 属于输入法」，
            // key_down 只消费标记——组字期间绝不关条、清词或跳下一条（弹窗同款做法）。
            .capture_action::<Escape>({
                let input = input.clone();
                let consumed = ime_consumed.clone();
                move |_, _, cx| {
                    if input.read(cx).is_composing() {
                        consumed.set(true);
                    }
                }
            })
            .capture_action::<Enter>({
                let input = input.clone();
                let consumed = ime_consumed.clone();
                move |_, _, cx| {
                    if input.read(cx).is_composing() {
                        consumed.set(true);
                    }
                }
            })
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
                let key = ev.keystroke.key.as_str();
                if !matches!(key, "escape" | "enter" | "return") {
                    return;
                }
                let consumed = this
                    .clip_reader
                    .as_ref()
                    .map(|clip| clip.find.ime_key_consumed.replace(false))
                    .unwrap_or(false);
                let composing = this
                    .clip_reader
                    .as_ref()
                    .and_then(|clip| clip.find.input.as_ref())
                    .map(|input| input.read(cx).is_composing())
                    .unwrap_or(false);
                // 组字中的 Esc/Enter 属于输入法（取消候选 / 上屏候选）：只吞键。
                // 非组字态一律放行，冒泡给主键盘处理器照旧关条 / 上下循环；长按重复同理。
                if consumed || composing || ev.is_held {
                    cx.stop_propagation();
                }
            }))
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap(px(7.))
                    .items_center()
                    .child(icon_el(IconName::Search, 14., p.text_tertiary))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(Input::new(&input).appearance(false)),
                    ),
            );
        match count_label {
            Some(label) => {
                bar = bar.child(
                    div()
                        .flex_shrink_0()
                        .min_w(px(40.))
                        .px(px(4.))
                        .text_size(px(11.))
                        .text_color(p.text_tertiary)
                        .text_align(TextAlign::Right)
                        .child(label),
                );
            }
            None => {
                bar = bar.child(div().flex_shrink_0().w(px(40.)));
            }
        }
        bar = bar.child(prev).child(next).child(close);
        if let Some(tip) = tip {
            bar = bar.child(hover_tip_layer(
                div()
                    .absolute()
                    .top(px(40.))
                    .right(px(6.))
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.border)
                    .shadow(pill_shadow(p.is_dark))
                    .text_size(px(11.))
                    .line_height(relative(1.25))
                    .text_color(p.text)
                    .child(tip),
            ));
        }
        Some(bar.into_any_element())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui_reader_find_tests.rs"]
mod tests;
