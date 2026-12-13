//! 网页剪藏模式第三栏：常驻沉浸阅读器 + 划词高亮与批注 + 底部快捷归类栏 + 网页单图预览。

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::{
    MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin, RangeHighlight,
    TextView, TextViewState, TextViewStyle,
};
use gpui_kit::component::{h_flex, v_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::api::{Highlight, Item, ItemId, ItemKind, ItemStatus, Patch};
use crate::bg::Job;
use crate::palette::{alpha_mul, folder_color, transparent};
use crate::site_name;
use crate::ui::menu::list_natural_height;
use crate::ui::widgets::*;
use crate::AppView;

pub(crate) const HL_COLORS: [(&str, &str, u32); 5] = [
    ("yellow", "黄", 0xFACC15),
    ("green", "绿", 0x4ADE80),
    ("blue", "蓝", 0x60A5FA),
    ("pink", "粉", 0xF472B6),
    ("purple", "紫", 0xC084FC),
];

pub(crate) fn highlight_hsla(name: &str, is_dark: bool) -> Hsla {
    let hex = HL_COLORS
        .iter()
        .find(|(k, _, _)| *k == name)
        .map(|(_, _, h)| *h)
        .unwrap_or(0xFACC15);
    let mut c: Hsla = rgb(hex).into();
    c.a = if is_dark { 0.38 } else { 0.44 };
    c
}

pub(crate) fn highlight_dot_hsla(name: &str) -> Hsla {
    let hex = HL_COLORS
        .iter()
        .find(|(k, _, _)| *k == name)
        .map(|(_, _, h)| *h)
        .unwrap_or(0xFACC15);
    rgb(hex).into()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingSelection {
    pub start: usize,
    pub end: usize,
    pub quote: String,
}

/// 纯净阅读左缘刻度条的一条标题。
#[derive(Clone, Debug)]
pub(crate) struct TocEntry {
    /// 标题级别：1 / 2 / 3。
    pub level: u8,
    /// 去掉行内标记后的标题文字。
    pub title: String,
    /// 标题块在 TextView 分块列表里的下标；点击跳转与滚动高亮都靠它。
    pub block_ix: usize,
}

/// 从正文 Markdown 提取一至三级标题目录；无标题或解析失败返回空。
///
/// 必须用与 TextView 相同的 `markdown`（mdast）解析器与 GFM + 数学构造：
/// TextView 的虚拟列表一个顶层节点一行，`block_ix` 才能直接与
/// `ListState::logical_scroll_top` 对应。
fn extract_toc(markdown: &str) -> Vec<TocEntry> {
    use gpui_kit::component::text::markdown_ast::Node;
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(markdown, &options)
    }))
    .ok()
    .and_then(|result| result.ok());
    let Some(Node::Root(root)) = parsed else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (ix, node) in root.children.iter().enumerate() {
        let Node::Heading(heading) = node else {
            continue;
        };
        if !(1..=3).contains(&heading.depth) {
            continue;
        }
        let title = heading_text(&heading.children)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if title.is_empty() {
            continue;
        }
        out.push(TocEntry {
            level: heading.depth,
            title,
            block_ix: ix,
        });
    }
    out
}

fn heading_text(nodes: &[gpui_kit::component::text::markdown_ast::Node]) -> String {
    use gpui_kit::component::text::markdown_ast::Node;
    let mut out = String::new();
    for node in nodes {
        match node {
            Node::Text(text) => out.push_str(&text.value),
            Node::InlineCode(code) => out.push_str(&code.value),
            Node::InlineMath(math) => out.push_str(&math.value),
            Node::Image(image) => out.push_str(&image.alt),
            Node::Break(_) => out.push(' '),
            other => {
                if let Some(children) = other.children() {
                    out.push_str(&heading_text(children));
                }
            }
        }
    }
    out
}

/// 目录刻度条布局：间距随标题数收缩（上限 10px），整列高度绝不超过阅读区预算。
fn toc_tick_layout(count: usize, max_rail_h: f32) -> (f32, f32) {
    let count = count.max(1);
    let slot = (max_rail_h / count as f32).min(10.0);
    (slot, slot * count as f32)
}

/// 正文列左右内边距：滚动条由 TextView 内建、贴自身右缘绘制，滚动视口必须拉满
/// 整个面板，滚动条才能贴住面板右缘；文字排版宽度用内边距还原成原先
/// 「居中 `max_w` 列 + 左 `side_pad` + 右 28」的几何，换行位置不变。
fn reader_column_pads(pane_w: f32, content_max_w: f32, side_pad: f32) -> (f32, f32) {
    let gutter = ((pane_w - content_max_w) * 0.5).max(0.0);
    (gutter + side_pad, gutter + 28.0)
}

/// 右侧划词标注抽屉的固定宽度（与 `render_annotations_sidebar` 同源）。
const ANNO_DRAWER_W: f32 = 276.0;
/// 正文列可读下限：常规版宽（740）的一半。抽屉并排会把正文压到这条线以下时，
/// 抽屉改为覆盖式浮层，不再继续挤压正文。
const MIN_READING_COL_W: f32 = 370.0;
/// 并排 <-> 浮层的滞回带：已浮层时，正文要宽过「下限 + 该带宽」才回到并排，
/// 避免窗口在阈值附近拖动时抽屉来回闪烁。
const ANNO_MODE_HYSTERESIS: f32 = 32.0;
/// 窄于该宽度时按紧凑档给目录卡预留左侧槽位。
const COMPACT_PANE_W: f32 = 780.0;
/// 紧凑档为目录卡预留的左槽宽。
const COMPACT_SIDE_PAD: f32 = 220.0;
/// 常规档左右内边距（右侧 28 为滚动条让位，见 `reader_column_pads`）。
const REGULAR_SIDE_PAD: f32 = 28.0;

/// 右侧划词标注抽屉的布局模式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AnnoDrawerMode {
    /// 抽屉作为右侧固定列并排占位（正文按并排几何收窄，但仍保可读下限）。
    SideBySide,
    /// 抽屉贴右缘覆盖为浮层：正文保持满宽，不再被挤压。
    Overlay,
}

/// 左侧内边距：紧凑档为目录卡预留槽位；若留槽会让正文跌破可读下限，
/// 收回目录槽（目录卡本就以悬停浮层展开），优先保住正文宽度。
fn reader_side_pad(pane_w: f32, content_max_w: f32) -> f32 {
    let reserved = if pane_w < COMPACT_PANE_W {
        COMPACT_SIDE_PAD
    } else {
        REGULAR_SIDE_PAD
    };
    let (l, r) = reader_column_pads(pane_w, content_max_w, reserved);
    if (pane_w - l - r).max(0.0) < MIN_READING_COL_W {
        REGULAR_SIDE_PAD
    } else {
        reserved
    }
}

/// 抽屉并排时正文列的实际宽度（按标准目录槽计算、不收槽）：
/// 并排只在它仍不破可读下限时成立。
fn anno_text_width(pane_w: f32, content_max_w: f32) -> f32 {
    let narrowed = (pane_w - ANNO_DRAWER_W).max(0.0);
    let reserved = if narrowed < COMPACT_PANE_W {
        COMPACT_SIDE_PAD
    } else {
        REGULAR_SIDE_PAD
    };
    let (l, r) = reader_column_pads(narrowed, content_max_w, reserved);
    (narrowed - l - r).max(0.0)
}

/// 批注抽屉布局判定：并排为默认；正文会跌破可读下限时转浮层。
/// `prev` 为上一帧模式，用于滞回：已并排跌到下限定值才转浮层，
/// 已浮层要宽过「下限 + 滞回带」才回并排。
fn anno_drawer_mode(
    pane_w: f32,
    content_max_w: f32,
    prev: Option<AnnoDrawerMode>,
) -> AnnoDrawerMode {
    let text_w = anno_text_width(pane_w, content_max_w);
    let fits = text_w >= MIN_READING_COL_W;
    match prev {
        Some(AnnoDrawerMode::SideBySide) if fits => AnnoDrawerMode::SideBySide,
        Some(AnnoDrawerMode::Overlay) if text_w < MIN_READING_COL_W + ANNO_MODE_HYSTERESIS => {
            AnnoDrawerMode::Overlay
        }
        _ => {
            if fits {
                AnnoDrawerMode::SideBySide
            } else {
                AnnoDrawerMode::Overlay
            }
        }
    }
}

/// 阅读区的两种呈现：打磨过的纯净正文，或原生内嵌的离线网页快照。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ReaderViewMode {
    /// 默认：GPUI 排版的纯净阅读。
    #[default]
    Clean,
    /// 原生内嵌 WebView 渲染的离线快照（保留网页原样式与本地图片）。
    Snapshot,
}

pub(crate) struct ClipReaderState {
    pub id: ItemId,
    pub item: Option<Item>,
    pub dir: Option<PathBuf>,
    pub snapshot: Option<PathBuf>,
    pub markdown: Option<String>,
    /// 视频条目的可播放状态（非视频恒为 `None`）。
    pub video: Option<crate::bg::ReaderVideoState>,
    pub error: Option<String>,
    pub loading: bool,
    pub tv_state: Option<Entity<TextViewState>>,
    pub _tv_sub: Option<Subscription>,
    pub was_selecting: bool,
    pub sync_sel_frames: u8,
    pub active_hl_color: String,
    pub sel_anchor_pos: Option<Point<Pixels>>,
    pub sel_popover_pos: Option<Point<Pixels>>,
    pub pending_sel: Option<PendingSelection>,
    pub typography_open: bool,
    /// 归档按钮的轻量二次确认气泡；未确认前绝不执行归档。
    pub archive_confirm_open: bool,
    /// 挂载 TextView 时的展示用 Markdown（首行缩进开启时段落带全角空格前缀）；
    /// 高亮同步以它为「渲染源已就绪」的比对基准。
    pub display_markdown: Option<String>,
    /// 展示偏移与正文偏移的互换表（首行缩进关闭时为空表）。
    pub indent_map: IndentMap,
    /// 当前呈现方式：纯净阅读 / 网页快照（无快照或非文章时固定 Clean）。
    pub view_mode: ReaderViewMode,
    pub annotations_open: bool,
    /// 批注抽屉布局模式；None = 抽屉关闭，下次打开按当前宽度重新判定。
    pub anno_mode: Option<AnnoDrawerMode>,
    pub bottom_folder_open: bool,
    pub tag_input: Option<(Entity<InputState>, Subscription)>,
    pub editing_hl: Option<(String, Entity<InputState>, Subscription)>,
    /// 当前文章的划词高亮 / 批注撤销栈（快照整组 highlights）。
    pub hl_history: HighlightHistory,
    /// TextView 的 Markdown 异步解析尚未提交时挂起的高亮同步：
    /// 挂载时同步一次必然拿不到渲染文本，解析提交后必须再同步一次才能画出底色。
    pub hl_sync_pending: bool,
    /// 正文本地动图 URI -> 静态首帧缓存路径（避免 GPUI 全帧解码）。
    pub image_overrides: HashMap<String, PathBuf>,
    /// 当前文章的正文 Markdown 扩展（公式 + 图片版位），随 TextView 一起重建。
    pub tv_extensions: Option<MarkdownExtensions>,
    /// 版位扩展固化的内容列宽；None 表示当前文章没有可预留版位的图片。
    pub ext_width: Option<f32>,
    /// 列宽防抖重建的代数号：只有最后一次计划的重建会生效。
    pub width_rebuild_gen: u64,
    /// 正文一至三级标题目录；空表示没有标题，不显示目录。
    pub toc: Vec<TocEntry>,
    /// 当前章节下标（按滚动位置跟随）；None 表示还在首个标题之前。
    pub toc_current: Option<usize>,
    /// 鼠标悬停在左缘刻度条 / 目录卡上。
    pub toc_hovered: bool,
    /// 点击刻度固定目录（触屏 / 键盘路径），移出后仍保持展开。
    pub toc_pinned: bool,
    /// Esc / 点卡片外临时压下；指针重新进入刻度条后复位。
    pub toc_dismissed: bool,
    /// 打开后要定位并滚到的搜索词（来自 Ctrl+K 正文命中 / 就地搜索）；
    /// 正文解析就绪后消费一次即清。
    pub pending_find: Option<String>,
    /// 最近一帧的逻辑滚动位置（块下标），E2E 取证与目录跟随共用。
    pub last_scroll_top: Option<usize>,
}

impl ClipReaderState {
    /// 目录当前是否可见：悬停展开或点击固定，且未被 Esc / 外点临时压下。
    pub(crate) fn toc_open(&self) -> bool {
        (self.toc_hovered || self.toc_pinned) && !self.toc_dismissed
    }
}

/// 视频时长：`m:ss`，超过一小时用 `h:mm:ss`。
fn duration_label(ms: u64) -> String {
    let total = ms / 1000;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// 视频平台展示名：已知平台给中文名，其余按来源站点。
fn video_platform_label(item: &Item) -> Option<String> {
    let platform = item
        .source_url
        .as_deref()
        .and_then(fullfold_core::video::detect_platform);
    match platform.as_deref() {
        Some("x") => Some("X".to_string()),
        Some("weibo") => Some("微博".to_string()),
        Some("xiaohongshu") => Some("小红书".to_string()),
        _ => item
            .source_url
            .as_deref()
            .and_then(|url| site_name(Some(url))),
    }
}

/// 播放区中央的半透明提示（加载 / 下载中 / 降级说明）。
fn video_scrim_text(p: &crate::palette::Palette, text: &str, strong: bool) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p(px(20.))
        .child(
            div()
                .px(px(12.))
                .py(px(6.))
                .rounded(px(8.))
                .bg(hsla(0., 0., 0., if strong { 0.62 } else { 0.5 }))
                .text_size(px(12.5))
                .line_height(relative(1.4))
                .text_color(hsla(0., 0., 1., 0.94))
                .child(text.to_string()),
        )
}

/// 划词高亮与批注的轻量撤销/重做栈。
///
/// 以整组 `Vec<Highlight>` 快照入栈：添加、改色、修改批注、删除都可整体回退，
/// 且不依赖后端事务；每次真实改动前压栈，撤销/重做互换快照。
#[derive(Clone, Default)]
pub(crate) struct HighlightHistory {
    undo: Vec<Vec<Highlight>>,
    redo: Vec<Vec<Highlight>>,
}

const HL_HISTORY_CAP: usize = 60;

impl HighlightHistory {
    /// 改动前记录当前状态；新改动会清空重做链。
    pub(crate) fn record(&mut self, current: &[Highlight]) {
        if self.undo.last().is_some_and(|last| last == current) {
            return;
        }
        self.undo.push(current.to_vec());
        if self.undo.len() > HL_HISTORY_CAP {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// 撤销：返回上一份快照，并把当前状态压入重做链。
    pub(crate) fn undo(&mut self, current: &[Highlight]) -> Option<Vec<Highlight>> {
        let prev = self.undo.pop()?;
        self.redo.push(current.to_vec());
        Some(prev)
    }

    /// 重做：返回下一份快照，并把当前状态压回撤销链。
    pub(crate) fn redo(&mut self, current: &[Highlight]) -> Option<Vec<Highlight>> {
        let next = self.redo.pop()?;
        self.undo.push(current.to_vec());
        Some(next)
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

impl ClipReaderState {
    pub fn loading(id: ItemId) -> Self {
        Self {
            id,
            item: None,
            dir: None,
            snapshot: None,
            markdown: None,
            video: None,
            error: None,
            loading: true,
            tv_state: None,
            _tv_sub: None,
            was_selecting: false,
            sync_sel_frames: 0,
            active_hl_color: "yellow".to_string(),
            sel_anchor_pos: None,
            sel_popover_pos: None,
            pending_sel: None,
            typography_open: false,
            archive_confirm_open: false,
            display_markdown: None,
            indent_map: IndentMap::default(),
            view_mode: ReaderViewMode::Clean,
            annotations_open: false,
            anno_mode: None,
            bottom_folder_open: false,
            tag_input: None,
            editing_hl: None,
            hl_history: HighlightHistory::default(),
            hl_sync_pending: false,
            image_overrides: HashMap::new(),
            tv_extensions: None,
            ext_width: None,
            width_rebuild_gen: 0,
            toc: Vec::new(),
            toc_current: None,
            toc_hovered: false,
            toc_pinned: false,
            toc_dismissed: false,
            pending_find: None,
            last_scroll_top: None,
        }
    }

    /// item 数据（高亮/标签等）写回的目标 ID：一律取正在展示的条目。
    ///
    /// 切条目过渡期 `id` 已指向新条目 B，而 `item` 仍是屏幕上正在展示的
    /// 旧条目 A；此时按 `id` 写回会把 A 上的改动错算到 B 头上。
    pub(crate) fn displayed_item_id(&self) -> Option<&ItemId> {
        self.item.as_ref().map(|i| &i.id)
    }
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 阅读顶栏右侧实际渲染的按钮（从左到右）；tooltip 槽位据此动态倒序计算。
fn visible_reader_tools(has_origin: bool, is_article: bool) -> Vec<&'static str> {
    let mut tools = Vec::with_capacity(7);
    if has_origin {
        tools.push("rp:origin");
    }
    if is_article {
        tools.push("rp:typo");
        tools.push("rp:anno");
    }
    tools.push("rp:share");
    tools.push("rp:archive");
    tools.push("rp:more");
    tools.push("rp:inspector");
    tools
}

/// 阅读区大图页选图：动图永远走静态缩略图，静态图优先原图。
pub(crate) fn preferred_reader_image(
    ext: &str,
    original: Option<PathBuf>,
    thumb_1024: Option<PathBuf>,
    thumb_512: Option<PathBuf>,
) -> Option<PathBuf> {
    if crate::is_animated_ext(ext) {
        thumb_1024.or(thumb_512)
    } else {
        original.or(thumb_1024).or(thumb_512)
    }
}

fn resolve_link_url(href: &str, base: Option<&str>) -> Option<String> {
    let raw = href.trim();
    if raw.is_empty() || raw.starts_with('#') {
        return None;
    }
    if raw.starts_with("http://") || raw.starts_with("https://") || raw.starts_with("mailto:") {
        return Some(raw.to_string());
    }
    let base = base?.trim();
    if let Some(rest) = raw.strip_prefix("//") {
        let scheme = base.split_once("://").map(|(s, _)| s).unwrap_or("https");
        return Some(format!("{scheme}://{rest}"));
    }
    if raw.starts_with('/') {
        let (scheme, after) = base.split_once("://")?;
        let origin = after.split('/').next()?;
        return Some(format!("{scheme}://{origin}{raw}"));
    }
    let base_dir = base.rsplit_once('/').map(|(d, _)| d).unwrap_or(base);
    Some(format!("{base_dir}/{raw}"))
}

/// TextView 的 Markdown 解析提交判定：只有渲染源与正文一致时，源区间偏移才可用。
fn highlight_resync_ready(pending: bool, rendered_source: &str, markdown: &str) -> bool {
    pending && !markdown.is_empty() && rendered_source == markdown
}

/// 在渲染文本里找查询词：整串优先，其次逐个分词；ASCII 大小写不敏感。
/// 返回渲染串坐标系（reveal_range 用的坐标系）的字节区间。
fn find_text_range(hay: &str, query: &str) -> Option<std::ops::Range<usize>> {
    let query = query.trim();
    if query.is_empty() || hay.is_empty() {
        return None;
    }
    let lower = hay.to_lowercase();
    let lower_ok = lower.len() == hay.len();
    let candidates = std::iter::once(query).chain(query.split_whitespace());
    for cand in candidates {
        if cand.is_empty() {
            continue;
        }
        if let Some(pos) = hay.find(cand) {
            return Some(pos..pos + cand.len());
        }
        let cand_lower = cand.to_lowercase();
        if lower_ok && cand_lower.len() == cand.len() {
            if let Some(pos) = lower.find(&cand_lower) {
                return Some(pos..pos + cand.len());
            }
        }
    }
    None
}

fn resolve_highlight_source_range(markdown: &str, hl: &Highlight) -> Option<std::ops::Range<usize>> {
    if hl.start < hl.end
        && hl.end <= markdown.len()
        && markdown.is_char_boundary(hl.start)
        && markdown.is_char_boundary(hl.end)
    {
        let slice = &markdown[hl.start..hl.end];
        if hl.quote.is_empty() || slice == hl.quote || slice.contains(&hl.quote) {
            return Some(hl.start..hl.end);
        }
    }
    if !hl.quote.is_empty() {
        if let Some(pos) = markdown.find(&hl.quote) {
            return Some(pos..pos + hl.quote.len());
        }
    }
    if hl.start < hl.end
        && hl.end <= markdown.len()
        && markdown.is_char_boundary(hl.start)
        && markdown.is_char_boundary(hl.end)
    {
        return Some(hl.start..hl.end);
    }
    None
}

// ---------- 阅读字体预设 ----------

/// 阅读字体预设（设置值, 排版浮层标签）；`system` 使用应用默认字体，不强行指定字族。
pub(crate) const READER_FONT_PRESETS: [(&str, &str); 4] = [
    ("system", "黑体"),
    ("serif", "宋体"),
    ("kai", "楷体"),
    ("round", "圆体"),
];

/// 各预设在各平台上的候选字族：按顺序取第一个真正安装的；全都缺省时静默回退默认字体。
/// Windows 中文环境的字体族名会被 DirectWrite 本地化（“宋体/楷体/幼圆”），
/// 因此英文族名与本地化族名都要列上。
fn font_candidates(preset: &str) -> &'static [&'static str] {
    #[cfg(target_os = "macos")]
    {
        match preset {
            "serif" => &["Songti SC", "STSong", "SimSun", "宋体"],
            "kai" => &["Kaiti SC", "STKaiti", "KaiTi", "楷体"],
            "round" => &["Yuanti SC", "STYuanti", "YouYuan", "幼圆"],
            _ => &[],
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        match preset {
            "serif" => &["SimSun", "宋体", "NSimSun", "新宋体", "Songti SC"],
            "kai" => &["KaiTi", "楷体", "STKaiti", "Kaiti SC"],
            "round" => &["YouYuan", "幼圆", "Yuanti SC", "STYuanti"],
            _ => &[],
        }
    }
}

static AVAILABLE_FONTS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// 进程内缓存一次平台字体族清单：字体安装表在运行期不变，枚举本身较慢。
fn available_fonts(cx: &App) -> &'static [String] {
    AVAILABLE_FONTS.get_or_init(|| cx.text_system().all_font_names())
}

/// 预设命中的首选已安装字族；找不到返回 `None`（调用方不设置字族，即静默回退默认）。
pub(crate) fn resolve_reader_font(preset: &str, available: &[String]) -> Option<SharedString> {
    font_candidates(preset).iter().find_map(|candidate| {
        available
            .iter()
            .find(|name| name.eq_ignore_ascii_case(candidate))
            .map(|name| SharedString::from(name.clone()))
    })
}

// ---------- 首行缩进与行内 HTML 改写（渲染层） ----------

/// 展示层编辑：把原文改写成展示串（首行缩进、sup/sub/kbd/small 载体化），
/// 原文（`clip.markdown`）与磁盘上的 content.md 一字不改；渲染/划词偏移经本表互换。
///
/// - 首行缩进：给每个正文段首插入 `U+3000 U+3000`（6 字节）；
/// - 行内标签：`<sup>x</sup>` 等改写成载体图片，长度随内容变化。
#[derive(Clone, Debug, Default)]
pub(crate) struct IndentMap {
    /// 按原文位置升序的编辑；源区间为空的是插入。
    edits: Vec<MapEdit>,
}

/// 一条展示层编辑：原文区间 → 展示区间。
#[derive(Clone, Debug, PartialEq, Eq)]
struct MapEdit {
    src: std::ops::Range<usize>,
    dst: std::ops::Range<usize>,
    /// 插入类编辑：恰落在插入点时与旧版一致映射到插入之后。
    insertion: bool,
}

/// 区间边界的方向：落入改写内部时，起点贴改写头、终点贴改写尾。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edge {
    Start,
    End,
}

impl IndentMap {
    /// 生成展示用 Markdown 与偏移表。
    pub(crate) fn build_display(orig: &str, indent: bool) -> (String, Self) {
        let rewrites = crate::ui::reader_inline_html::inline_html_rewrites(orig);
        let points = if indent {
            body_paragraph_starts(orig)
        } else {
            Vec::new()
        };
        if rewrites.is_empty() && points.is_empty() {
            return (orig.to_string(), Self::default());
        }
        // 事件按原文位置合并：同一位置先插缩进、再换行内标签。
        enum Ev<'a> {
            Indent(usize),
            Rewrite(&'a crate::ui::reader_inline_html::InlineHtmlRewrite),
        }
        let mut events: Vec<(usize, u8, Ev)> = Vec::with_capacity(points.len() + rewrites.len());
        for p in points {
            events.push((p, 0, Ev::Indent(p)));
        }
        for r in &rewrites {
            events.push((r.src.start, 1, Ev::Rewrite(r)));
        }
        events.sort_by_key(|(pos, order, _)| (*pos, *order));

        let mut out = String::with_capacity(orig.len() + 64);
        let mut last = 0usize;
        let mut edits = Vec::with_capacity(events.len());
        for (_, _, ev) in events {
            match ev {
                Ev::Indent(p) => {
                    if p < last || p > orig.len() {
                        continue;
                    }
                    out.push_str(&orig[last..p]);
                    let dst_start = out.len();
                    out.push_str("　　");
                    edits.push(MapEdit {
                        src: p..p,
                        dst: dst_start..out.len(),
                        insertion: true,
                    });
                    last = p;
                }
                Ev::Rewrite(r) => {
                    if r.src.start < last || r.src.end > orig.len() {
                        continue;
                    }
                    out.push_str(&orig[last..r.src.start]);
                    let dst_start = out.len();
                    out.push_str(&r.replacement);
                    edits.push(MapEdit {
                        src: r.src.clone(),
                        dst: dst_start..out.len(),
                        insertion: false,
                    });
                    last = r.src.end;
                }
            }
        }
        out.push_str(&orig[last..]);
        (out, Self { edits })
    }

    /// 是否存在首行缩进插入（复制时据此剥离行首全角空格）。
    pub(crate) fn has_indent(&self) -> bool {
        self.edits.iter().any(|e| e.insertion)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    /// 原文偏移 → 展示偏移。边界恰好落在段首时映射到缩进之后，避免高亮盖住空白。
    pub(crate) fn to_display(&self, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
        self.map_point(range.start, Edge::Start)..self.map_point(range.end, Edge::End)
    }

    fn map_point(&self, at: usize, edge: Edge) -> usize {
        let mut delta: isize = 0;
        for e in &self.edits {
            if e.insertion {
                if at >= e.src.start {
                    delta += e.dst.len() as isize;
                    continue;
                }
                break;
            }
            if at >= e.src.end {
                delta += e.dst.len() as isize - (e.src.end - e.src.start) as isize;
                continue;
            }
            if at > e.src.start {
                return match edge {
                    Edge::Start => e.dst.start,
                    Edge::End => e.dst.end,
                };
            }
            break;
        }
        (at as isize + delta).max(0) as usize
    }

    /// 展示偏移 → 原文偏移。落在缩进空格内部的边界夹回段落起点。
    pub(crate) fn to_source(&self, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
        self.unmap_point(range.start, Edge::Start)..self.unmap_point(range.end, Edge::End)
    }

    fn unmap_point(&self, at: usize, edge: Edge) -> usize {
        let mut shift: isize = 0;
        for e in &self.edits {
            if at < e.dst.start {
                break;
            }
            if at < e.dst.end {
                if e.insertion {
                    return e.src.start;
                }
                return match edge {
                    Edge::Start => e.src.start,
                    Edge::End => e.src.end,
                };
            }
            shift += e.src.len() as isize - (e.dst.end - e.dst.start) as isize;
        }
        (at as isize + shift).max(0) as usize
    }
}

/// 复制文本的回摆：首行缩进是展示层加的行首成对全角空格，复制时按行首还原。
pub(crate) fn strip_render_indent(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at_line_start = true;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if at_line_start {
            at_line_start = false;
            if ch == '　' && chars.peek() == Some(&'　') {
                chars.next();
                continue;
            }
        }
        out.push(ch);
        if ch == '\n' {
            at_line_start = true;
        }
    }
    out
}

/// 顶层正文段落（排除标题、列表、代码块与纯图片段落）的起始偏移。
fn body_paragraph_starts(markdown: &str) -> Vec<usize> {
    use gpui_kit::component::text::markdown_ast::Node;
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(markdown, &options)
    }))
    .ok()
    .and_then(|result| result.ok());
    let Some(Node::Root(root)) = parsed else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for node in &root.children {
        let Node::Paragraph(paragraph) = node else {
            continue;
        };
        if image_paragraph_image(paragraph).is_some() {
            continue;
        }
        if let Some(pos) = node.position() {
            out.push(pos.start.offset);
        }
    }
    out
}

// ---------- 图片默认居中（渲染层） ----------

/// 居中图片块的扩展名。
pub(crate) const CENTER_IMAGE_NAME: &str = "fullfold-center-image";

/// 一个被接管为「居中块」的纯图片段落。
#[derive(Clone)]
struct CenteredImage {
    dest: String,
    alt: String,
    title: Option<String>,
    width: Option<f32>,
    height: Option<f32>,
    /// 图片外层包裹的链接（点击同正文链接，走系统浏览器）。
    link: Option<String>,
}

/// 段落是否「只有一个图片」：允许空白文本节点，允许外面套一层链接。
/// 返回图片节点与链接地址；混合图文段落返回 `None`，保持 TextView 原生内联排版。
fn image_paragraph_image<'a>(
    paragraph: &'a gpui_kit::component::text::markdown_ast::Paragraph,
) -> Option<(&'a gpui_kit::component::text::markdown_ast::Image, Option<String>)> {
    use gpui_kit::component::text::markdown_ast::Node;
    let meaningful = || {
        paragraph
            .children
            .iter()
            .filter(|child| !matches!(child, Node::Text(text) if text.value.trim().is_empty()))
    };
    let mut kids = meaningful();
    let first = kids.next()?;
    if kids.next().is_some() {
        return None;
    }
    let (image, link) = match first {
        Node::Image(image) => (image, None),
        Node::Link(link) => {
            let mut inner = link
                .children
                .iter()
                .filter(|child| !matches!(child, Node::Text(text) if text.value.trim().is_empty()));
            let Node::Image(image) = inner.next()? else {
                return None;
            };
            if inner.next().is_some() {
                return None;
            }
            (image, Some(link.url.clone()))
        }
        _ => return None,
    };
    // 行内标签载体（sup/sub/kbd/small 改写产物）不是正文图片，让给行内插件。
    if crate::ui::reader_inline_html::is_carrier_alt(&image.alt) {
        return None;
    }
    Some((image, link))
}

fn centered_image_data(
    sizes: &HashMap<String, (f32, f32)>,
    node: &gpui_kit::component::text::markdown_ast::Node,
) -> Option<CenteredImage> {
    let gpui_kit::component::text::markdown_ast::Node::Paragraph(paragraph) = node else {
        return None;
    };
    let (image, link) = image_paragraph_image(paragraph)?;
    let dest = image.url.trim().to_string();
    if dest.is_empty() {
        return None;
    }
    let (width, height) = match sizes.get(&dest) {
        Some(&(w, h)) => (Some(w), Some(h)),
        None => (None, None),
    };
    // 图注：title 优先，缺省回退到 alt（主流阅读器都展示 alt）。
    let title = image
        .title
        .clone()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .or_else(|| {
            let alt = image.alt.trim();
            (!alt.is_empty()).then(|| alt.to_string())
        });
    Some(CenteredImage {
        dest,
        alt: image.alt.clone(),
        title,
        width,
        height,
        link,
    })
}

/// 可交互图片的稳定元素 id：click 记账只在带全局 id 的交互元素上注册，
/// 无 id 的 img 收得到 mouse_down 但永远收不到 click。源文档字节偏移跨重建稳定。
fn interactive_image_id(prefix: &str, node: &MarkdownNode) -> ElementId {
    let start = node.source_range().map(|range| range.start).unwrap_or(0);
    ElementId::Name(format!("{prefix}:{start}").into())
}

/// 纯图片段落改画成整行居中块（含图注）；链接包裹的图片保留原跳转行为，
/// 未包链接的本地静态图点击打开单图灯箱（动图不接管）。
pub(crate) struct CenteredImagePlugin {
    sizes: HashMap<String, (f32, f32)>,
    resolver: crate::reader_images::ReaderImageResolver,
    base_url: Option<String>,
    on_click: Option<crate::reader_images::ImageClickFn>,
}

impl CenteredImagePlugin {
    pub(crate) fn new(
        sizes: HashMap<String, (f32, f32)>,
        resolver: crate::reader_images::ReaderImageResolver,
        base_url: Option<String>,
        on_click: Option<crate::reader_images::ImageClickFn>,
    ) -> Self {
        Self {
            sizes,
            resolver,
            base_url,
            on_click,
        }
    }
}

impl MarkdownPlugin for CenteredImagePlugin {
    fn name(&self) -> &str {
        CENTER_IMAGE_NAME
    }
    fn is_block(&self) -> bool {
        true
    }

    fn parse(
        &self,
        node: &gpui_kit::component::text::markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let data = centered_image_data(&self.sizes, node)?;
        let source = cx.node_source(node)?;
        Some(
            MarkdownNode::new(CENTER_IMAGE_NAME, data)
                .text(source.to_string())
                .markdown(source.to_string()),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let Some(data) = node.data::<CenteredImage>() else {
            return div().into_any_element();
        };
        let build_image = || {
            let mut image = img(self.resolver.source(&data.dest)).object_fit(ObjectFit::Contain);
            match (data.width, data.height) {
                (Some(width), Some(height)) => image.w(px(width)).h(px(height)),
                // 旧条目没有版位记录：与原生图片同样的策略，解码后按固有尺寸限制在列宽内。
                _ => image.max_w(relative(1.)),
            }
        };
        let image: AnyElement = if let Some(link) = data.link.as_deref() {
            if let Some(target) = resolve_link_url(link, self.base_url.as_deref()) {
                // 与灯箱分支同样拦下拖选冒泡，图链点击才收得到。
                build_image()
                    .id(interactive_image_id("reader-img", node))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| cx.open_url(&target))
                    .into_any_element()
            } else {
                build_image().into_any_element()
            }
        } else if let Some(handler) =
            crate::reader_images::clickable_image(&self.on_click, &self.resolver, &data.dest)
        {
            let dest = data.dest.clone();
            // TextView 用 mouse_down 启动拖选：不拦冒泡则 click 永远收不到（gpui-base 自带用例同款写法）。
            // `.id()` 不能省：click 记账只在带全局 id 的交互元素上注册，
            // 无 id 元素收得到 mouse_down 但永远收不到 click。
            build_image()
                .id(interactive_image_id("reader-img", node))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    handler(&dest, window, cx);
                })
                .into_any_element()
        } else {
            build_image().into_any_element()
        };
        let mut block = v_flex()
            .w_full()
            .items_center()
            .justify_center()
            .py(px(4.))
            .child(image);
        if let Some(title) = &data.title {
            let mut caption_color = window.text_style().color;
            caption_color.a *= 0.62;
            block = block.child(
                div()
                    .mt(px(6.))
                    .max_w(relative(1.))
                    .text_size(px(12.))
                    .line_height(relative(1.4))
                    .text_color(caption_color)
                    .child(title.clone()),
            );
        }
        block.into_any_element()
    }
}

/// 行内代码芯片的内边距/圆角/底色：沿用 palette 的 hover 底与 RADIUS_CHIP，
/// 等宽字形由渲染器默认取主题 mono 族。
fn inline_code_chip_style(p: &crate::palette::Palette) -> StyleRefinement {
    StyleRefinement::default()
        .bg(p.hover)
        .rounded(px(crate::palette::RADIUS_CHIP))
        .px(px(4.))
        .py(px(1.))
}

/// 正文图片点击 → 单图灯箱：只接管本地静态图（动图保持静态首帧展示，不打开）。
fn reader_image_click_handler(
    weak: WeakEntity<AppView>,
    resolver: crate::reader_images::ReaderImageResolver,
) -> crate::reader_images::ImageClickFn {
    std::sync::Arc::new(move |dest: &str, _window: &mut Window, cx: &mut App| {
        let ext = std::path::Path::new(dest)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        if crate::is_animated_ext(ext) {
            return;
        }
        let crate::reader_images::ResolvedImage::Local(path) = resolver.resolve(dest) else {
            return;
        };
        let _ = weak.update(cx, |app, cx| app.open_clean_image_preview(path, cx));
    })
}

/// 阅读分段「纯净 / 快照」与侧栏空间切换共用 `widgets::seg_slide_thumb`
/// （瓷片底 + 细描边 + 滑块阴影 + 百分比定位），材质只认 seg_thumb token。
impl AppView {
    pub fn open_clip_in_pane(&mut self, id: ItemId, cx: &mut Context<Self>) {
        self.flush_highlight_note(cx);
        self.open_clip_in_pane_unflushed(id, cx);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 打开剪藏要定位的词：面板正文命中优先，其次当前就地搜索词。
    fn take_clip_find(&mut self) -> Option<String> {
        self.pending_panel_find.take().or_else(|| {
            if self.search_open && !self.search_text.trim().is_empty() {
                Some(self.search_text.trim().to_string())
            } else {
                None
            }
        })
    }

    fn open_clip_in_pane_unflushed(&mut self, id: ItemId, cx: &mut Context<Self>) {
        let find = self.take_clip_find();
        if let Some(cur) = &self.clip_reader {
            if cur.id == id {
                // 已在看的就是这篇：只补一次定位，不重载正文。
                if let Some(query) = find {
                    if let Some(clip) = &mut self.clip_reader {
                        clip.pending_find = Some(query);
                    }
                    self.reveal_clip_find(cx);
                }
                return;
            }
        }
        // 切文章会条件卸载顶栏按钮，复位悬停意图，避免旧气泡残留。
        self.hover_intent.reset();
        // 关键：切换期间不丢弃上一篇已加载的内容。旧 item / 正文 / 顶栏 / 底部归类栏
        // 原样留在屏幕上，等新条目数据（含图片预处理）就绪后一次性原子替换；
        // 否则底部 38px 归类栏会消失再出现、顶栏「打开原文」也会闪断导致相邻按钮横移。
        match &mut self.clip_reader {
            Some(clip) => {
                clip.id = id.clone();
                clip.loading = true;
                clip.error = None;
                // 只清掉属于上一篇的临时编辑态；展示用字段（item/markdown/tv_state/
                // dir/snapshot/image_overrides/view_mode）全部保留。
                clip.tag_input = None;
                clip.editing_hl = None;
                clip.hl_history = HighlightHistory::default();
                clip.bottom_folder_open = false;
                clip.pending_sel = None;
                clip.sel_popover_pos = None;
                clip.active_hl_color = "yellow".to_string();
            }
            None => {
                self.clip_reader = Some(ClipReaderState::loading(id.clone()));
            }
        }
        if let Some(query) = find {
            if let Some(clip) = &mut self.clip_reader {
                clip.pending_find = Some(query);
            }
        }
        self.bg.send(Job::ArticleFull(id.clone()));
        let _ = self.original_for_preview(&id);
    }

    /// 新条目（含正文与图片映射）就绪后，一次性替换当前展示内容。
    ///
    /// 返回 `false` 表示结果已过期（用户已切到别的条目），调用方直接丢弃。
    /// 旧正文的图片纹理只在这一刻交还有界缓存——切条目时就释放会让保留展示的
    /// 上一篇正文瞬间变空白。
    fn commit_reader_article(
        &mut self,
        id: ItemId,
        item: Item,
        dir: Option<PathBuf>,
        snapshot: Option<PathBuf>,
        markdown: Option<String>,
        image_overrides: HashMap<String, PathBuf>,
        error: Option<String>,
    ) -> bool {
        if self.clip_reader.as_ref().map(|c| &c.id) != Some(&id) {
            return false;
        }
        self.queue_reader_image_releases();
        let Some(clip) = self.clip_reader.as_mut() else {
            return false;
        };
        clip.item = Some(item);
        clip.dir = dir;
        clip.snapshot = snapshot;
        clip.markdown = markdown;
        // 视频状态由调用方在提交后补写；文章与图片条目必须清空，避免沿用上一条目。
        clip.video = None;
        clip.image_overrides = image_overrides;
        clip.tv_extensions = None;
        clip.ext_width = None;
        clip.error = error;
        clip.loading = false;
        clip.tv_state = None;
        clip._tv_sub = None;
        clip.pending_sel = None;
        clip.sel_popover_pos = None;
        // 与旧行为一致：切到新条目统一落回纯净阅读；快照入口由顶栏按需再开。
        clip.view_mode = ReaderViewMode::Clean;
        // 文章复位不带动画：滑块直接回到「纯净阅读」，不从上一次的旧相位滑过来。
        self.reader_seg_slide.jump(0.0);
        true
    }

    /// 加载失败：清空展示内容并落到错误态。
    fn fail_reader_article(&mut self, id: ItemId, message: String) -> bool {
        if self.clip_reader.as_ref().map(|c| &c.id) != Some(&id) {
            return false;
        }
        self.queue_reader_image_releases();
        let Some(clip) = self.clip_reader.as_mut() else {
            return false;
        };
        clip.item = None;
        clip.dir = None;
        clip.snapshot = None;
        clip.markdown = None;
        clip.video = None;
        clip.image_overrides.clear();
        clip.tv_extensions = None;
        clip.ext_width = None;
        clip.tv_state = None;
        clip._tv_sub = None;
        clip.error = Some(message);
        clip.loading = false;
        clip.view_mode = ReaderViewMode::Clean;
        self.reader_seg_slide.jump(0.0);
        true
    }

    pub fn apply_article_full(
        &mut self,
        id: ItemId,
        item_res: std::result::Result<Item, String>,
        dir: Option<PathBuf>,
        markdown: Option<std::result::Result<String, String>>,
        snapshot: Option<PathBuf>,
        video: Option<crate::bg::ReaderVideoState>,
        cx: &mut Context<Self>,
    ) {
        if self.clip_reader.as_ref().map(|c| &c.id) != Some(&id) {
            return;
        }
        let mut item = match item_res {
            Ok(item) => item,
            Err(e) => {
                if self.fail_reader_article(id, e) {
                    cx.notify();
                }
                return;
            }
        };

        // 打开即自动标记为已读（Cubox 标准体验）。先改在条目副本上，
        // 后续提交时不会被补丁回包把已读状态顶回去。
        if !item.read {
            item.read = true;
            self.set_read_for(vec![id.clone()], true, false, cx);
        }

        if item.kind != ItemKind::Article {
            if self.commit_reader_article(id.clone(), item, dir, snapshot, None, HashMap::new(), None) {
                // 视频条目：提交后补上可播放状态（文章路径恒为 None）。
                if let Some(clip) = self.clip_reader.as_mut()
                    && clip.id == id
                {
                    clip.video = video;
                }
                cx.notify();
            }
            return;
        }

        let markdown = match markdown {
            Some(Ok(md)) => md,
            Some(Err(e)) => {
                if self.commit_reader_article(
                    id,
                    item,
                    dir,
                    snapshot,
                    None,
                    HashMap::new(),
                    Some(e),
                ) {
                    cx.notify();
                }
                return;
            }
            None => {
                // 正常流程总会带正文；缺失时按「无正文」提交，绝不沿用上一篇正文。
                if self.commit_reader_article(id, item, dir, snapshot, None, HashMap::new(), None)
                {
                    cx.notify();
                }
                return;
            }
        };

        // 远程图片没有网络加载器：先记入 failed_images，
        // 让顶部的「N 张外链图片未本地化」提示如实出现；
        // 用户已点 × 关闭过提示的条目不重新累计。
        if !item.failed_images_dismissed {
            record_remote_images(&mut item.failed_images, &markdown);
        }

        let cache = self
            .lib
            .as_ref()
            .map(|l| crate::reader_frames::cache_dir(&l.root));
        match (dir.clone(), cache) {
            (Some(dir), Some(cache)) => {
                let plan = crate::reader_frames::plan(&markdown, &dir, &cache);
                if reader_wait_frames(&plan) {
                    // 有动图首帧 / 超大静态图要解码：保留上一篇展示，后台处理完再原子切换。
                    self.start_reader_frames(id, item, dir, cache, markdown, snapshot, cx);
                } else if let crate::reader_frames::HydratePlan::Ready(overrides) = plan {
                    if self.commit_reader_article(
                        id,
                        item,
                        Some(dir),
                        snapshot,
                        Some(markdown),
                        overrides,
                        None,
                    ) {
                        self.rebuild_clip_text_view(cx);
                    }
                }
                cx.notify();
            }
            _ => {
                if self.commit_reader_article(
                    id,
                    item,
                    dir,
                    snapshot,
                    Some(markdown),
                    HashMap::new(),
                    None,
                ) {
                    self.rebuild_clip_text_view(cx);
                }
                cx.notify();
            }
        }
        if crate::boot_perf::enabled() {
            let bytes = self
                .clip_reader
                .as_ref()
                .and_then(|c| c.markdown.as_ref())
                .map(|m| m.len())
                .unwrap_or(0);
            println!("CLIP_READY bytes={bytes} proc={}ms", crate::boot_perf::ms());
        }
    }

    /// 后台生成正文图片预处理映射，完成后回到 UI 线程原子提交并重建 TextView。
    fn start_reader_frames(
        &mut self,
        id: ItemId,
        item: Item,
        dir: PathBuf,
        cache: PathBuf,
        markdown: String,
        snapshot: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let bg = cx.background_executor().clone();
        let task = cx.spawn(async move |this, cx| {
            let md_for_bg = markdown.clone();
            let dir_for_bg = dir.clone();
            let cache_for_bg = cache.clone();
            let frames = bg
                .spawn(async move {
                    crate::reader_frames::hydrate(&md_for_bg, &dir_for_bg, &cache_for_bg)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.clip_reader.as_ref().map(|c| &c.id) != Some(&id) {
                    return;
                }
                if app.commit_reader_article(
                    id.clone(),
                    item,
                    Some(dir),
                    snapshot,
                    Some(markdown),
                    frames,
                    None,
                ) {
                    app.rebuild_clip_text_view(cx);
                }
                // 首帧解码完成是「载入态 → 正文」的唯一时机，必须显式唤醒；
                // 只靠子 TextView 的观察回调会在静止窗口里漏掉这一帧。
                cx.notify();
            });
        });
        task.detach();
    }

    /// 阅读正文列几何：(面板宽, 内容列最大宽, 紧凑侧距, 是否紧凑, 面板左缘)。
    fn reader_pane_geometry(&self) -> (f32, f32, f32, bool, f32) {
        let max_w = self.reader_max_w();
        let sidebar = if self.clip_focus_mode {
            0.0
        } else {
            self.sidebar_spring.value.max(0.0)
        };
        let feed = if self.clip_focus_mode {
            0.0
        } else {
            self.content_w
        };
        let mut pane_w = self.reader_pane_base_width();
        // 抽屉并排时占掉右侧固定宽度；浮层模式不动正文几何（见 anno_drawer_mode）。
        if self.anno_drawer_side_by_side() {
            pane_w -= ANNO_DRAWER_W;
        }
        let compact = pane_w < COMPACT_PANE_W;
        let side_pad = reader_side_pad(pane_w, max_w);
        (pane_w, max_w, side_pad, compact, sidebar + feed)
    }

    /// 设置里的阅读版宽档位。
    fn reader_max_w(&self) -> f32 {
        match self.settings.reader_width.as_str() {
            "narrow" => 620.0,
            "wide" => 880.0,
            _ => 740.0,
        }
    }

    /// 阅读面板未扣除抽屉时的宽度。与真实布局同源：信息栏宽度按弹簧当前值取
    /// （inspector.rs 以 spring.value 设宽），收起动画期间弹簧尚未归零，
    /// 若按 collapsed() 立即取 0 会把面板估宽，正文短暂变窄。
    fn reader_pane_base_width(&self) -> f32 {
        let sidebar = if self.clip_focus_mode {
            0.0
        } else {
            self.sidebar_spring.value.max(0.0)
        };
        let feed = if self.clip_focus_mode {
            0.0
        } else {
            self.content_w
        };
        let inspector = self.inspector_spring.value.max(0.0);
        crate::overlay_pos::pane_width(self.viewport_w, sidebar, feed, inspector)
    }

    /// 抽屉当前是否为并排占位（打开且未进入浮层模式）。
    fn anno_drawer_side_by_side(&self) -> bool {
        self.clip_reader
            .as_ref()
            .map(|c| c.annotations_open && c.anno_mode != Some(AnnoDrawerMode::Overlay))
            .unwrap_or(false)
    }

    /// 每帧渲染前定稿抽屉布局模式：并排仅在正文不破可读下限时成立。
    /// 快照模式的原生子窗口恒在 GPUI 层之上，浮层会被盖住，固定并排。
    fn resolve_anno_drawer_mode(&mut self, anno_open: bool, snapshot_mode: bool) {
        let next = if !anno_open {
            None
        } else if snapshot_mode {
            Some(AnnoDrawerMode::SideBySide)
        } else {
            let pane_w = self.reader_pane_base_width();
            let max_w = self.reader_max_w();
            let prev = self.clip_reader.as_ref().and_then(|c| c.anno_mode);
            Some(anno_drawer_mode(pane_w, max_w, prev))
        };
        if let Some(clip) = &mut self.clip_reader {
            clip.anno_mode = next;
        }
    }

    /// 正文实际可用的文字宽度（面板宽减去左右内边距）。
    fn reader_content_width(&self) -> f32 {
        let (pane_w, max_w, side_pad, _, _) = self.reader_pane_geometry();
        let (pad_l, pad_r) = reader_column_pads(pane_w, max_w, side_pad);
        (pane_w - pad_l - pad_r).max(0.0)
    }

    /// 当前文章的正文 Markdown 扩展：公式排版 + 图片版位 + 提示块/折叠/嵌入占位 +
    /// 行内 HTML 标签载体。返回扩展与固化的内容列宽（没有可预留图片时第二项为 `None`）。
    fn reader_markdown_extensions(
        &self,
        content_w: f32,
        weak: WeakEntity<AppView>,
    ) -> (MarkdownExtensions, Option<f32>) {
        let base = crate::math::extensions();
        let Some(clip) = &self.clip_reader else {
            return (base, None);
        };
        let inline = clip
            .item
            .as_ref()
            .map(|item| item.inline_images.as_slice())
            .unwrap_or(&[]);
        let sizes = crate::reader_images::reserved_sizes(inline, content_w);
        let has_sizes = !sizes.is_empty();
        let resolver = crate::reader_images::ReaderImageResolver::new(
            clip.dir.clone(),
            clip.image_overrides.clone(),
        );
        let base_url = clip.item.as_ref().and_then(|item| item.source_url.clone());
        let item_key = clip
            .item
            .as_ref()
            .map(|item| item.id.clone())
            .unwrap_or_default();
        let on_click = reader_image_click_handler(weak, resolver.clone());
        // 两个图片插件始终注册（块级居中 + 行内固定版位），保证扩展配置在
        // 宽度重建前后保持一致；纯居中不依赖列宽，只有版位表需要列宽。
        let extensions = base
            .plugin(CenteredImagePlugin::new(
                sizes.clone(),
                resolver.clone(),
                base_url,
                Some(on_click.clone()),
            ))
            .plugin(crate::reader_images::SizedImagePlugin::new(
                sizes,
                resolver.clone(),
                Some(on_click),
            ))
            .plugin(crate::ui::reader_inline_html::InlineHtmlPlugin);
        let extensions =
            crate::ui::reader_blocks::register_reader_blocks(extensions, &item_key, resolver);
        let ext_width = if has_sizes { Some(content_w) } else { None };
        (extensions, ext_width)
    }

    /// 内容列宽变化后按新宽度防抖重建版位扩展：扩展 revision 触发一次重解析，
    /// 块数不变，列表按锚点重测，滚动位置与正在读的内容保持不动。
    fn maybe_reschedule_reader_width_rebuild(&mut self, content_w: f32, cx: &mut Context<Self>) {
        let Some(clip) = &mut self.clip_reader else {
            return;
        };
        if clip.tv_state.is_none() {
            return;
        }
        let Some(built_w) = clip.ext_width else {
            return;
        };
        if (content_w - built_w).abs() < 8.0 {
            return;
        }
        clip.width_rebuild_gen = clip.width_rebuild_gen.wrapping_add(1);
        let generation = clip.width_rebuild_gen;
        let bg = cx.background_executor().clone();
        let task = cx.spawn(async move |this, cx| {
            bg.timer(std::time::Duration::from_millis(180)).await;
            let _ = this.update(cx, |app, cx| {
                let stale = app.clip_reader.as_ref().map(|c| c.width_rebuild_gen)
                    != Some(generation);
                if stale {
                    return;
                }
                app.rebuild_reader_extensions(cx);
            });
        });
        task.detach();
    }

    /// 按当前内容列宽重建版位扩展（不动 TextView 本体与滚动锚）。
    fn rebuild_reader_extensions(&mut self, cx: &mut Context<Self>) {
        if self
            .clip_reader
            .as_ref()
            .and_then(|c| c.tv_state.as_ref())
            .is_none()
        {
            return;
        }
        let content_w = self.reader_content_width();
        let weak = cx.weak_entity();
        let (extensions, ext_width) = self.reader_markdown_extensions(content_w, weak);
        if let Some(clip) = &mut self.clip_reader {
            clip.tv_extensions = Some(extensions);
            clip.ext_width = ext_width;
        }
        cx.notify();
    }

    fn rebuild_clip_text_view(&mut self, cx: &mut Context<Self>) {
        let Some(md) = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.markdown.clone())
        else {
            cx.notify();
            return;
        };
        // 公式排版字体（KaTeX）与正文 Markdown 扩展：行内 `$…$` / 块级 `$$…$$`。
        crate::math::load_fonts(cx);
        let weak = cx.weak_entity();
        let (extensions, ext_width) =
            self.reader_markdown_extensions(self.reader_content_width(), weak);
        // 展示用 Markdown：首行缩进开启时在正文段首插入全角空格，原文一字不改。
        let (display, indent_map) = IndentMap::build_display(&md, self.settings.reader_indent);
        let tv = cx.new(|cx| TextViewState::markdown(&display, cx));
        // 目录条目与 TextView 共用同一解析器；滚动时用列表首行块下标反推当前章节。
        let toc = extract_toc(&md);
        if let Some(clip) = &mut self.clip_reader {
            clip.toc = toc;
            clip.toc_current = None;
        }
        {
            let weak = cx.weak_entity();
            tv.read(cx).list_state().set_scroll_handler(
                move |event: &gpui_kit::ListScrollEvent, _window, cx: &mut gpui_kit::App| {
                    let _ = weak.update(cx, |this: &mut AppView, cx| {
                        let Some(clip) = &mut this.clip_reader else {
                            return;
                        };
                        let next = clip
                            .toc
                            .iter()
                            .rposition(|entry| entry.block_ix <= event.visible_range.start);
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_toc_scroll_start = Some(event.visible_range.start);
                        }
                        if next != clip.toc_current {
                            clip.toc_current = next;
                            #[cfg(feature = "devtools")]
                            {
                                this.dev_dirty = true;
                            }
                            cx.notify();
                        }
                    });
                },
            );
        }
        // 解析提交与否决定挂载时的首次高亮同步能否命中：记下挂起态，
        // 观察回调在解析落地（渲染源与展示串一致）后再补一次同步。
        let display_for_sub = display.clone();
        let sub = cx.observe(&tv, move |this, state, cx| {
            let (is_sel, src_range, text) = {
                let s = state.read(cx);
                (s.is_selecting(), s.selected_source_range(), s.selected_text())
            };
            if let Some(clip) = &mut this.clip_reader {
                if is_sel {
                    clip.was_selecting = true;
                    clip.sync_sel_frames = 2;
                } else if let Some(range) = src_range {
                    // TextView 的源偏移落在「展示用 Markdown」上；存高亮前映射回正文偏移。
                    let source_range = clip.indent_map.to_source(range.clone());
                    let fallback = clip
                        .markdown
                        .as_deref()
                        .and_then(|m| m.get(source_range.clone()))
                        .unwrap_or("");
                    let quote = if !text.trim().is_empty() {
                        text.trim().to_string()
                    } else {
                        fallback.trim().to_string()
                    };
                    if !quote.is_empty() && source_range.start < source_range.end {
                        clip.pending_sel = Some(PendingSelection {
                            start: source_range.start,
                            end: source_range.end,
                            quote,
                        });
                    }
                    clip.was_selecting = false;
                    clip.sync_sel_frames = 1;
                } else if clip.was_selecting {
                    // 刚结束一次拖选，选区坐标可能在下一帧 paint 才写入 document，安排 2 帧后置同步。
                    clip.was_selecting = false;
                    clip.sync_sel_frames = 2;
                }
                // 注意：当外部点击导致 TextSelection 清空选区时，不在这里直接抹掉 pending_sel，
                // 避免用户刚按下高亮条按钮（MouseDown）就提前销毁浮动条与选区。
            }
            // 后台解析刚提交：补一次高亮同步，否则打开文章时既有的划词底色永远画不出来。
            let expected = this
                .clip_reader
                .as_ref()
                .and_then(|c| c.display_markdown.clone())
                .unwrap_or_else(|| display_for_sub.clone());
            let parsed_ready = this
                .clip_reader
                .as_ref()
                .is_some_and(|c| c.hl_sync_pending)
                && {
                    let s = state.read(cx);
                    highlight_resync_ready(true, s.rendered_text().source(), &expected)
                };
            if parsed_ready {
                if let Some(clip) = &mut this.clip_reader {
                    clip.hl_sync_pending = false;
                }
                this.sync_clip_highlights(cx);
            }
            // 搜索定位：解析就绪后的任意订阅事件都重试一次；文本未就绪时自留，
            // 消费成功后 pending_find 清空，后续事件零开销。
            if this
                .clip_reader
                .as_ref()
                .is_some_and(|c| c.pending_find.is_some())
            {
                this.reveal_clip_find(cx);
            }
            cx.notify();
        });
        if let Some(clip) = &mut self.clip_reader {
            clip.tv_state = Some(tv);
            clip._tv_sub = Some(sub);
            clip.tv_extensions = Some(extensions);
            clip.ext_width = ext_width;
            clip.display_markdown = Some(display.clone());
            clip.indent_map = indent_map;
            clip.pending_sel = None;
            clip.hl_sync_pending = true;
        }
        self.sync_clip_highlights(cx);
        // 新 TextView 挂载后立刻重绘，不再依赖高亮同步或下一次鼠标移动。
        cx.notify();
    }

    pub fn sync_clip_highlights(&mut self, cx: &mut Context<Self>) {
        let is_dark = self.palette.is_dark;
        let Some(clip) = &self.clip_reader else {
            return;
        };
        let (Some(tv), Some(md), Some(item)) = (&clip.tv_state, &clip.markdown, &clip.item) else {
            return;
        };
        let highlights = item.highlights.clone();
        let md = md.clone();
        let tv = tv.clone();
        let indent_map = clip.indent_map.clone();
        tv.update(cx, |state, cx| {
            let rendered = state.rendered_text();
            let mut ranges = Vec::new();
            for hl in &highlights {
                // 高亮偏移存在正文坐标系里；TextView 的源偏移是展示串坐标系，先互换。
                let mapped = resolve_highlight_source_range(&md, hl)
                    .map(|src_range| indent_map.to_display(src_range))
                    .and_then(|src_range| rendered.range_for_source(src_range))
                    .or_else(|| {
                        let q = hl.quote.trim();
                        if q.is_empty() {
                            return None;
                        }
                        let pos = rendered.as_str().find(q)?;
                        Some(pos..pos + q.len())
                    });
                if let Some(r_range) = mapped {
                    ranges.push(RangeHighlight::new(r_range, highlight_hsla(&hl.color, is_dark)));
                }
            }
            let _ = state.set_range_highlights(ranges, cx);
        });
    }

    pub fn create_highlight_from_pending(
        &mut self,
        sel: PendingSelection,
        color: &str,
        open_note: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (id, hl, mut next_list, tv_opt) = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            clip.pending_sel = None;
            clip.sel_popover_pos = None;
            clip.active_hl_color = color.to_string();
            let Some(item) = &mut clip.item else {
                return;
            };
            let hl_id = format!("hl_{:x}", now_unix_ms());
            clip.hl_history.record(&item.highlights);
            let hl = Highlight {
                id: hl_id,
                start: sel.start,
                end: sel.end,
                quote: sel.quote,
                color: color.to_string(),
                note: String::new(),
                created_at: now_unix_ms(),
            };
            item.highlights.push(hl.clone());
            item.highlights.sort_by_key(|h| h.start);
            if open_note {
                clip.annotations_open = true;
            }
            (
                // 写回目标取正在展示的 item.id：切条目过渡期 clip.id 已指向新条目。
                item.id.clone(),
                hl,
                item.highlights.clone(),
                clip.tv_state.clone(),
            )
        };
        if let Some(tv) = tv_opt {
            tv.update(cx, |s, cx| s.clear_selection(cx));
        }
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(std::mem::take(&mut next_list)),
                ..Default::default()
            },
        });
        if open_note {
            self.start_edit_highlight_note(hl.id, String::new(), window, cx);
        } else {
            self.show_notice("已添加划词高亮".into());
        }
        cx.notify();
    }

    pub fn start_edit_highlight_note(
        &mut self,
        hl_id: String,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flush_highlight_note(cx);
        let input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("写下你的批注，Enter 保存…");
            if !initial.is_empty() {
                st.set_value(initial, window, cx);
            }
            st
        });
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let hl_id_sub = hl_id.clone();
        let sub = cx.subscribe_in(&input, window, move |this, ent, ev: &InputEvent, _, cx| {
            // 回车保存；点去别处（失焦）也先落盘，绝不把未提交草稿留在输入框里。
            if note_commits_on(ev) {
                let text = ent.read(cx).value().trim().to_string();
                this.commit_highlight_note(&hl_id_sub, text, cx);
            }
        });
        if let Some(clip) = &mut self.clip_reader {
            clip.editing_hl = Some((hl_id, input, sub));
        }
        cx.notify();
    }

    /// 导出/打开弹窗前把当前批注草稿落盘（未按回车的文字也不丢）。
    pub fn flush_highlight_note(&mut self, cx: &mut Context<Self>) {
        let Some((hl_id, input)) = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.editing_hl.as_ref())
            .map(|(id, input, _)| (id.clone(), input.clone()))
        else {
            return;
        };
        let text = input.read(cx).value().trim().to_string();
        self.commit_highlight_note(&hl_id, text, cx);
    }

    pub fn commit_highlight_note(&mut self, hl_id: &str, note: String, cx: &mut Context<Self>) {
        let (id, list) = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            clip.editing_hl = None;
            let Some(item) = &mut clip.item else {
                return;
            };
            let changed = item
                .highlights
                .iter()
                .find(|h| h.id == hl_id)
                .is_some_and(|h| h.note != note);
            if !changed {
                cx.notify();
                return;
            }
            clip.hl_history.record(&item.highlights);
            if let Some(h) = item.highlights.iter_mut().find(|h| h.id == hl_id) {
                h.note = note;
            }
            (item.id.clone(), item.highlights.clone())
        };
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(list),
                ..Default::default()
            },
        });
        self.show_notice("已保存批注".into());
        cx.notify();
    }

    pub fn update_highlight_color(&mut self, hl_id: &str, color: &str, cx: &mut Context<Self>) {
        let (id, list) = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            let Some(item) = &mut clip.item else {
                return;
            };
            let changed = item
                .highlights
                .iter()
                .find(|h| h.id == hl_id)
                .is_some_and(|h| h.color != color);
            if !changed {
                cx.notify();
                return;
            }
            clip.hl_history.record(&item.highlights);
            if let Some(h) = item.highlights.iter_mut().find(|h| h.id == hl_id) {
                h.color = color.to_string();
            }
            (item.id.clone(), item.highlights.clone())
        };
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(list),
                ..Default::default()
            },
        });
        cx.notify();
    }

    pub fn delete_highlight(&mut self, hl_id: &str, cx: &mut Context<Self>) {
        let (id, list) = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            if matches!(&clip.editing_hl, Some((eid, _, _)) if eid == hl_id) {
                clip.editing_hl = None;
            }
            let Some(item) = &mut clip.item else {
                return;
            };
            clip.hl_history.record(&item.highlights);
            item.highlights.retain(|h| h.id != hl_id);
            (item.id.clone(), item.highlights.clone())
        };
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(list),
                ..Default::default()
            },
        });
        self.show_notice("已删除高亮".into());
        cx.notify();
    }

    /// 撤销最近一次划词高亮 / 批注改动（Ctrl+Z / Cmd+Z）。
    pub fn undo_highlight_change(&mut self, cx: &mut Context<Self>) -> bool {
        let (id, next, has_more) = {
            let Some(clip) = &mut self.clip_reader else {
                return false;
            };
            let Some(item) = &mut clip.item else {
                return false;
            };
            let current = item.highlights.clone();
            let Some(prev) = clip.hl_history.undo(&current) else {
                return false;
            };
            item.highlights = prev;
            (item.id.clone(), item.highlights.clone(), clip.hl_history.can_undo())
        };
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(next),
                ..Default::default()
            },
        });
        self.show_notice(if has_more {
            "已撤销标注改动".into()
        } else {
            "已撤销到初始标注".into()
        });
        cx.notify();
        true
    }

    /// 重做被撤销的划词高亮 / 批注改动（Ctrl+Shift+Z / Ctrl+Y）。
    pub fn redo_highlight_change(&mut self, cx: &mut Context<Self>) -> bool {
        let (id, next) = {
            let Some(clip) = &mut self.clip_reader else {
                return false;
            };
            let Some(item) = &mut clip.item else {
                return false;
            };
            let current = item.highlights.clone();
            let Some(next) = clip.hl_history.redo(&current) else {
                return false;
            };
            item.highlights = next;
            (item.id.clone(), item.highlights.clone())
        };
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(next),
                ..Default::default()
            },
        });
        self.show_notice("已重做标注改动".into());
        cx.notify();
        true
    }

    pub fn reveal_highlight(&mut self, hl_id: &str, cx: &mut Context<Self>) {
        let Some(clip) = &self.clip_reader else {
            return;
        };
        let (Some(tv), Some(md), Some(item)) = (&clip.tv_state, &clip.markdown, &clip.item) else {
            return;
        };
        let Some(hl) = item.highlights.iter().find(|h| h.id == hl_id).cloned() else {
            return;
        };
        let src_range = resolve_highlight_source_range(md, &hl);
        let indent_map = clip.indent_map.clone();
        let tv = tv.clone();
        tv.update(cx, |state, cx| {
            let rendered = state.rendered_text();
            let mapped = src_range
                // 高亮偏移在正文坐标系；TextView 源偏移是展示串坐标系（含缩进前缀），先互换。
                .map(|r| indent_map.to_display(r))
                .and_then(|r| rendered.range_for_source(r))
                .or_else(|| {
                    let q = hl.quote.trim();
                    if q.is_empty() {
                        return None;
                    }
                    let pos = rendered.as_str().find(q)?;
                    Some(pos..pos + q.len())
                });
            if let Some(r_range) = mapped {
                let _ = state.reveal_range(r_range, cx);
            }
        });
    }

    /// 搜索定位：把正文滚到查询词第一次出现的位置。正文尚未解析出文本时不消费，
    /// 留给解析就绪回调重试；返回 true 表示已消费（找到与否都算）。
    pub(crate) fn reveal_clip_find(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(clip) = &self.clip_reader else {
            return false;
        };
        let Some(query) = clip.pending_find.clone() else {
            return false;
        };
        let Some(tv) = clip.tv_state.clone() else {
            return false;
        };
        let mut ready = false;
        tv.update(cx, |state, cx| {
            let rendered = state.rendered_text();
            let hay = rendered.as_str();
            if hay.is_empty() {
                return;
            }
            ready = true;
            if let Some(range) = find_text_range(hay, &query) {
                let _ = state.reveal_range(range, cx);
            }
        });
        if ready {
            if let Some(clip) = &mut self.clip_reader {
                clip.pending_find = None;
            }
        }
        ready
    }

    pub fn copy_all_highlights_md(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.clip_reader.as_ref().and_then(|c| c.item.as_ref()) else {
            return;
        };
        if item.highlights.is_empty() {
            self.show_notice("当前文章还没有高亮标注".into());
            return;
        }
        let mut out = format!("# {} · 高亮标注\n\n", item.title);
        if let Some(url) = &item.source_url {
            out.push_str(&format!("> 原文：{url}\n\n"));
        }
        for hl in &item.highlights {
            out.push_str(&format!("> {}\n", hl.quote.replace('\n', "\n> ")));
            if !hl.note.trim().is_empty() {
                out.push_str(&format!("\n批注：{}\n", hl.note.trim()));
            }
            out.push('\n');
        }
        cx.write_to_clipboard(ClipboardItem::new_string(out));
        self.show_notice(format!("已复制 {} 条高亮标注", item.highlights.len()));
        cx.notify();
    }

    /// 剪藏右栏复制：若用户在正文里有划词选区，只复制选区；否则复制整篇（Markdown + HTML）。
    pub fn clip_reader_copy(&mut self, cx: &mut Context<Self>) -> bool {
        let selected = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.tv_state.as_ref())
            .map(|tv| tv.read(cx).selected_text())
            .filter(|s| !s.is_empty());
        if let Some(text) = selected {
            // 首行缩进是渲染层效果：复制时把行首的成对全角空格还原掉。
            let text = if self
                .clip_reader
                .as_ref()
                .is_some_and(|c| c.indent_map.has_indent())
            {
                strip_render_indent(&text)
            } else {
                text
            };
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.show_notice("已复制选中文字".into());
            cx.notify();
            return true;
        }
        let Some(clip) = &self.clip_reader else {
            return false;
        };
        let Some(item) = &clip.item else {
            return false;
        };
        if item.kind == ItemKind::Image {
            self.bg.send(Job::CopyItems(vec![item.id.clone()]));
            return true;
        }
        let Some(markdown) = clip.markdown.clone() else {
            self.show_notice("正文还在加载，稍后再试".into());
            cx.notify();
            return true;
        };
        let title = item.title.clone();
        let source = clip_source_line(item);
        let dir = clip.dir.clone();
        let plain = match &dir {
            Some(dir) => crate::absolutize_markdown_images(&markdown, dir),
            None => markdown.clone(),
        };
        let img_src = {
            let dir = dir.clone();
            move |dest: &str| match &dir {
                Some(dir) if !dest.contains("://") => crate::clipboard::file_url(&dir.join(dest)),
                _ => dest.to_string(),
            }
        };
        let html = crate::clipboard::render_html(&title, &source, &markdown, img_src);
        let dual = crate::clipboard::write_text_and_html(&plain, &html);
        if !dual {
            cx.write_to_clipboard(ClipboardItem::new_string(plain));
            self.show_notice("已复制到剪贴板（Markdown）".into());
        } else {
            self.show_notice("已复制到剪贴板（Markdown + HTML）".into());
        }
        cx.notify();
        true
    }

    /// 正文导出数据：绝对化本地图片路径的 Markdown 与对应 HTML。
    fn clip_export_data(&self) -> Option<(String, String)> {
        let clip = self.clip_reader.as_ref()?;
        let item = clip.item.as_ref()?;
        let markdown = clip.markdown.as_ref()?;
        let dir = clip.dir.clone();
        let title = item.title.clone();
        let source = clip_source_line(item);
        let plain = match &dir {
            Some(dir) => crate::absolutize_markdown_images(markdown, dir),
            None => markdown.clone(),
        };
        let img_src = {
            let dir = dir.clone();
            move |dest: &str| match &dir {
                Some(dir) if !dest.contains("://") => crate::clipboard::file_url(&dir.join(dest)),
                _ => dest.to_string(),
            }
        };
        let html = crate::clipboard::render_html(&title, &source, markdown, img_src);
        Some((plain, html))
    }

    pub fn clip_reader_copy_markdown(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((plain, _)) = self.clip_export_data() else {
            self.show_notice("正文还在加载，稍后再试".into());
            cx.notify();
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(plain));
        self.show_notice("已复制 Markdown".into());
        cx.notify();
        true
    }

    pub fn clip_reader_copy_html(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((_, html)) = self.clip_export_data() else {
            self.show_notice("正文还在加载，稍后再试".into());
            cx.notify();
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(html));
        self.show_notice("已复制 HTML".into());
        cx.notify();
        true
    }

    /// 切换阅读字体预设：只存预设名，点击即生效并持久化。
    pub(crate) fn set_reader_font(&mut self, preset: &str, cx: &mut Context<Self>) {
        if !READER_FONT_PRESETS.iter().any(|(id, _)| *id == preset) {
            return;
        }
        if self.settings.reader_font == preset {
            return;
        }
        self.settings.reader_font = preset.to_string();
        self.save_preferences();
        cx.notify();
    }

    /// 切换首行缩进：展示用 Markdown 换代整篇重排，正文原文与高亮偏移不变。
    pub(crate) fn set_reader_indent(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.settings.reader_indent == on {
            return;
        }
        self.settings.reader_indent = on;
        self.save_preferences();
        if let Some(clip) = &mut self.clip_reader {
            if let (Some(md), Some(tv)) = (clip.markdown.clone(), clip.tv_state.clone()) {
                let (display, indent_map) = IndentMap::build_display(&md, on);
                clip.display_markdown = Some(display.clone());
                clip.indent_map = indent_map;
                clip.hl_sync_pending = true;
                // 复用同一 TextViewState：只换文本，列表实体与滚动锚不重建。
                tv.update(cx, |state, cx| state.set_text(&display, cx));
            }
        }
        self.sync_clip_highlights(cx);
        cx.notify();
    }

    /// 顶栏归档按钮 / 快捷键共用：归档或取消归档当前剪藏。
    pub fn toggle_clip_archive(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = self.clip_reader.as_ref().and_then(|c| c.item.clone()) else {
            return false;
        };
        if let Some(clip) = &mut self.clip_reader {
            clip.archive_confirm_open = false;
        }
        let archived = item.status == ItemStatus::Archived;
        let target = if archived {
            ItemStatus::Filed
        } else {
            ItemStatus::Archived
        };
        let msg = if archived { "已取消归档" } else { "已归档" };
        self.set_status_for(vec![item.id], target, msg.into(), cx);
        true
    }

    pub fn open_current_clip_source_url(&mut self) {
        let url = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.item.as_ref())
            .and_then(|it| it.source_url.clone())
            .or_else(|| {
                self.sel_item
                    .as_ref()
                    .and_then(|(_, it, _)| it.source_url.clone())
            });
        match url.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            Some(u) => self.bg.send(Job::OpenUrl(u)),
            None => self.show_notice("该条目没有原网页链接".into()),
        }
    }

    fn start_bottom_tag_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("输入标签名，Enter 添加"));
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let sub = cx.subscribe_in(&input, window, |this, ent, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                let raw = ent.read(cx).value().trim().to_string();
                if let Some(clip) = &mut this.clip_reader {
                    clip.tag_input = None;
                    // 底部归类栏操作的是正在展示的条目，过渡期同样不能拿 clip.id 误写新条目。
                    let target = clip.displayed_item_id().cloned();
                    if !raw.is_empty() {
                        let tags: Vec<String> = raw
                            .split(|c: char| c.is_whitespace() || c == ',' || c == '，')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned)
                            .collect();
                        if !tags.is_empty() {
                            if let Some(id) = target {
                                this.bg.send(Job::Patch {
                                    id,
                                    patch: Patch {
                                        add_tags: tags,
                                        ..Default::default()
                                    },
                                });
                            }
                        }
                    }
                }
                cx.notify();
            }
        });
        if let Some(clip) = &mut self.clip_reader {
            clip.tag_input = Some((input, sub));
        }
        cx.notify();
    }

    pub fn toggle_clip_focus(&mut self, cx: &mut Context<Self>) {
        self.clip_focus_mode = !self.clip_focus_mode;
        self.layout_sig = (255, 0, 0, 0, false);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    fn reader_tool_btn(
        &self,
        key: &str,
        icon: IconName,
        _tip_label: &str,
        active: bool,
        tint: Option<Hsla>,
        badge: Option<String>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let bg = if active {
            p.accent_soft
        } else if hover > 0.001 {
            alpha_mul(p.hover, hover)
        } else {
            transparent()
        };
        let fg = tint.unwrap_or(if active { p.accent } else { p.text_secondary });
        let mut btn = div()
            .id(key.to_string())
            .relative()
            .w(px(30.))
            .h(px(28.))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(icon, 15., fg));
        if let Some(text) = badge {
            btn = btn.child(
                div()
                    .absolute()
                    .top(px(2.))
                    .right(px(2.))
                    .min_w(px(12.))
                    .h(px(12.))
                    .px(px(3.))
                    .rounded(px(crate::palette::RADIUS_CHIP))
                    .bg(p.accent)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(8.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(white())
                    .child(text),
            );
        }
        btn
    }

    /// 「··· 更多」纯圆点按钮（比汉堡图标更贴近阅读顶栏语义）。
    fn reader_dots_btn(&self, key: &str, active: bool) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let bg = if active {
            p.accent_soft
        } else if hover > 0.001 {
            alpha_mul(p.hover, hover)
        } else {
            transparent()
        };
        let fg = if active { p.accent } else { p.text_secondary };
        div()
            .id(key.to_string())
            .w(px(30.))
            .h(px(28.))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .gap(px(2.5))
            .cursor_pointer()
            .child(div().w(px(3.)).h(px(3.)).rounded(px(2.)).bg(fg))
            .child(div().w(px(3.)).h(px(3.)).rounded(px(2.)).bg(fg))
            .child(div().w(px(3.)).h(px(3.)).rounded(px(2.)).bg(fg))
    }

    pub fn render_reader_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        // 信息栏展开时阅读区被并排挤窄：下限同步放宽，保证最小窗口也不把面板顶出屏幕。
        let inspector_open = self.inspector_spring.value > 0.5;
        let mut outer = v_flex()
            .relative()
            .flex_1()
            .min_w(px(if inspector_open { 300. } else { 360. }))
            .h_full()
            .bg(p.canvas)
            .overflow_hidden()
            // 阅读区所有图片（含 TextView 正文内联图）统一走有界图片缓存；
            // 切文章 / 关闭阅读时由 tick_animations 释放旧纹理。
            .image_cache(self.image_cache.clone());

        let Some(_clip_id) = self.clip_reader.as_ref().map(|c| c.id.clone()) else {
            return outer
                .items_center()
                .justify_center()
                .child(
                    v_flex()
                        .items_center()
                        .gap(px(10.))
                        .child(icon_el(IconName::BookOpen, 34., p.text_tertiary))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_secondary)
                                .child("选择一篇剪藏开始阅读"),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.text_tertiary)
                                .child("点击中间列表即点即读 · 浏览器按 Alt+Shift+S 一键剪藏"),
                        ),
                );
        };

        let item_opt = self.clip_reader.as_ref().and_then(|c| c.item.clone());
        let is_article = item_opt
            .as_ref()
            .map(|i| i.kind == ItemKind::Article)
            .unwrap_or(true);
        let hl_count = item_opt.as_ref().map(|i| i.highlights.len()).unwrap_or(0);
        let is_archived = item_opt
            .as_ref()
            .map(|i| i.status == ItemStatus::Archived)
            .unwrap_or(false);
        let source_url = item_opt.as_ref().and_then(|i| i.source_url.clone());
        let focus_mode = self.clip_focus_mode;
        let typo_open = self
            .clip_reader
            .as_ref()
            .map(|c| c.typography_open)
            .unwrap_or(false);
        let archive_confirm_open = self
            .clip_reader
            .as_ref()
            .map(|c| c.archive_confirm_open)
            .unwrap_or(false);
        let anno_open = self
            .clip_reader
            .as_ref()
            .map(|c| c.annotations_open)
            .unwrap_or(false);
        let has_snapshot = self
            .clip_reader
            .as_ref()
            .map(|c| c.snapshot.is_some())
            .unwrap_or(false);
        let more_open = self.popup == Some(crate::PopupKind::ReaderMore);
        let share_open = self.popup == Some(crate::PopupKind::ReaderShare);
        let mac = cfg!(target_os = "macos");
        let k = if mac { "⌘" } else { "Ctrl+" };
        let focus_tip = format!("专注阅读（{k}⇧F）");
        let origin_tip = format!("打开原文（{k}O）");
        let typo_tip = format!("排版与字号（{k}= / {k}-）");
        let anno_tip = format!("批注与高亮（{k}⇧H）");
        let share_tip = "分享 / 导出（⇧E）".to_string();
        // `E` 是全软件统一的归档 / 取消归档；`⌘⇧A` 保留为兼容快捷键。
        let archive_tip = if is_archived {
            "取消归档（E）".to_string()
        } else {
            "归档（E）".to_string()
        };
        let inspector_tip = format!("信息面板（{k}I）");
        let more_tip = "更多操作".to_string();
        // 窗口控制区连续避让：信息栏并排展开后阅读栏不再贴窗右缘，
        // 右簇按钮随之收回，与图库顶栏 window_controls_avoid 同一规则。
        let controls_avoid = if mac {
            0.0
        } else {
            (crate::WINDOW_CONTROLS_W - self.inspector_spring.value.max(0.0)).max(0.0)
        };

        // ---------- 顶部 52px 工具栏：统一纯图标，低频操作收进「··· 更多」 ----------
        let mut header = h_flex()
            .relative()
            .h(px(52.))
            .pl(px(10.))
            .gap(px(4.))
            .flex_shrink_0()
            .items_center()
            .border_b_1()
            .border_color(p.divider)
            .bg(p.canvas);
        header = header.pr(px(14.0 + controls_avoid));
        if focus_mode && mac {
            header = header.pl(px(crate::MAC_TRAFFIC_LIGHT_SAFE_W));
        }

        // 左：全屏专注阅读（最高频的沉浸开关，保留独立位置）
        header = header.child(
            self.reader_tool_btn(
                "rp:focus",
                if focus_mode {
                    IconName::Minimize2
                } else {
                    IconName::Maximize2
                },
                &focus_tip,
                focus_mode,
                None,
                None,
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("rp:focus", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("reader-top", "rp:focus");
                } else {
                    this.tip_leave("reader-top", "rp:focus");
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("reader-top", "rp:focus");
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_clip_focus(cx);
            })),
        );

        // 左二：纯净阅读 | 网页快照（仅文章且存在离线快照时出现）。
        if is_article && has_snapshot {
            header = header.child(self.reader_view_mode_toggle(cx));
        }

        // 中间空白区可拖窗
        header = header.child(
            div()
                .flex_1()
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        );

        // 右：高频 5 项 —— 原文 / 排版 / 批注 / 分享导出 / 归档，其余进「更多」。
        if let Some(url) = source_url.clone() {
            header = header.child(
                self.reader_tool_btn(
                    "rp:origin",
                    IconName::ExternalLink,
                    &origin_tip,
                    false,
                    None,
                    None,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("rp:origin", if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("reader-top", "rp:origin");
                    } else {
                        this.tip_leave("reader-top", "rp:origin");
                    }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("reader-top", "rp:origin");
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.bg.send(Job::OpenUrl(url.clone()));
                    cx.notify();
                })),
            );
        }

        if is_article {
            header = header.child(
                self.reader_tool_btn(
                    "rp:typo",
                    IconName::Type,
                    &typo_tip,
                    typo_open,
                    None,
                    None,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("rp:typo", if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("reader-top", "rp:typo");
                    } else {
                        this.tip_leave("reader-top", "rp:typo");
                    }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("reader-top", "rp:typo");
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(c) = &mut this.clip_reader {
                        c.typography_open = !c.typography_open;
                    }
                    this.close_popup();
                    cx.notify();
                })),
            );
        }

        if is_article {
            let badge = (hl_count > 0).then(|| hl_count.to_string());
            header = header.child(
                self.reader_tool_btn(
                    "rp:anno",
                    IconName::Highlighter,
                    &anno_tip,
                    anno_open,
                    None,
                    badge,
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("rp:anno", if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("reader-top", "rp:anno");
                    } else {
                        this.tip_leave("reader-top", "rp:anno");
                    }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("reader-top", "rp:anno");
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(c) = &mut this.clip_reader {
                        c.annotations_open = !c.annotations_open;
                    }
                    this.close_popup();
                    cx.notify();
                })),
            );
        }

        header = header.child(
            self.reader_tool_btn(
                "rp:share",
                IconName::Download,
                &share_tip,
                share_open,
                None,
                None,
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("rp:share", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("reader-top", "rp:share");
                } else {
                    this.tip_leave("reader-top", "rp:share");
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("reader-top", "rp:share");
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if this.popup == Some(crate::PopupKind::ReaderShare) {
                    this.close_popup();
                } else {
                    this.open_popup(crate::PopupKind::ReaderShare, false);
                }
                cx.notify();
            })),
        );

        header = header.child(
            self.reader_tool_btn(
                "rp:archive",
                if is_archived {
                    IconName::ArchiveRestore
                } else {
                    IconName::Archive
                },
                &archive_tip,
                false,
                None,
                None,
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("rp:archive", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("reader-top", "rp:archive");
                } else {
                    this.tip_leave("reader-top", "rp:archive");
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("reader-top", "rp:archive");
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                // 归档不可一眼撤销：先弹锚定按钮的轻量确认；取消归档保持一步直达。
                // 重复点击不在这里收气泡（mouse_down_out 已先收起再被点开属预期），
                // 关闭走 Esc / 取消 / 点其他位置。
                if is_archived {
                    this.toggle_clip_archive(cx);
                } else if let Some(clip) = &mut this.clip_reader {
                    clip.archive_confirm_open = true;
                    this.close_popup();
                    cx.notify();
                }
            })),
        );

        header = header.child(
            self.reader_dots_btn("rp:more", more_open)
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("rp:more", if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("reader-top", "rp:more");
                    } else {
                        this.tip_leave("reader-top", "rp:more");
                    }
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("reader-top", "rp:more");
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if this.popup == Some(crate::PopupKind::ReaderMore) {
                        this.close_popup();
                    } else {
                        this.open_popup(crate::PopupKind::ReaderMore, false);
                    }
                    cx.notify();
                })),
        );

        // 信息面板开关：顶栏最右按钮，位于「更多」右侧；窗口控制区避让由顶栏
        // 统一的右侧留白（WINDOW_CONTROLS_W）保证。再次点击本按钮收起面板。
        let inspector_open = !self.inspector_state.collapsed();
        let mut inspector_btn = self
            .reader_tool_btn(
                "rp:inspector",
                IconName::PanelRight,
                &inspector_tip,
                inspector_open,
                None,
                None,
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("rp:inspector", if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("reader-top", "rp:inspector");
                } else {
                    this.tip_leave("reader-top", "rp:inspector");
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.tip_press("reader-top", "rp:inspector");
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_inspector();
                cx.notify();
            }));
        #[cfg(feature = "devtools")]
        {
            inspector_btn = inspector_btn.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.inspector_toggle.clone(),
            ));
        }
        header = header.child(inspector_btn);

        #[cfg(feature = "devtools")]
        {
            header = header.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.reader_header.clone(),
            ));
        }
        outer = outer.child(header);

        let snapshot_mode = is_article
            && has_snapshot
            && self
                .clip_reader
                .as_ref()
                .map(|c| c.view_mode == ReaderViewMode::Snapshot)
                .unwrap_or(false);
        // 视频播放模式下原生播放器盖住正文区：顶栏气泡同样必须抑制。
        let video_mode = item_opt
            .as_ref()
            .map(|item| {
                item.kind == ItemKind::Video
                    && self
                        .clip_reader
                        .as_ref()
                        .and_then(|c| c.video.as_ref())
                        .is_some_and(|video| video.ready)
            })
            .unwrap_or(false);

        // 抽屉布局模式先于正文几何定稿：并排仅在正文不破可读下限时成立（带滞回）。
        self.resolve_anno_drawer_mode(is_article && anno_open, snapshot_mode);

        // 纯图标顶栏的悬停说明：自绘轻量气泡，避免依赖未挂载的全局 tooltip 宿主。
        // 网页快照 / 视频播放模式下抑制向下伸入内容区的气泡，避免鼠标移过顶栏按钮触发闪烁。
        let tip_base = 14.0 + controls_avoid;
        let mut hover_tip: Option<(String, f32, bool)> = None;
        if crate::snapshot_webview::should_render_reader_hover_tip(
            snapshot_mode || video_mode,
            typo_open,
            self.popup.is_some(),
        ) {
            // 025：由 HoverIntent 决定何时显示。首次 500ms，相邻 0ms，离开 400ms 宽限。
            if let Some(open_key) = self.hover_intent.open_key().map(str::to_string) {
                if open_key == "rp:focus" {
                    hover_tip = Some((focus_tip.clone(), 10.0, true));
                } else {
                    // 按当前实际渲染的右侧按钮倒序算槽位：单图剪藏没有排版/批注时不会错位。
                    let tools: Vec<(&str, &String)> = visible_reader_tools(
                        source_url.is_some(),
                        is_article,
                    )
                    .into_iter()
                    .map(|key| match key {
                        "rp:origin" => (key, &origin_tip),
                        "rp:typo" => (key, &typo_tip),
                        "rp:anno" => (key, &anno_tip),
                        "rp:share" => (key, &share_tip),
                        "rp:archive" => (key, &archive_tip),
                        "rp:inspector" => (key, &inspector_tip),
                        _ => (key, &more_tip),
                    })
                    .collect();
                    let last = tools.len().saturating_sub(1);
                    if let Some((idx, (_, text))) =
                        tools.iter().enumerate().find(|(_, (key, _))| *key == open_key)
                    {
                        let slot = last.saturating_sub(idx);
                        hover_tip = Some(((*text).clone(), tip_base + slot as f32 * 34.0, false));
                    }
                }
            }
        }

        // ---------- 中间正文区（主阅读 + 可选右侧标注抽屉） ----------
        let mut main_row = h_flex()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .overflow_hidden();

        // 切换条目时优先保留上一篇已加载的展示；只有「首屏还没有任何内容」才显示载入态，
        // 避免每次切文章都闪一次「正在载入内容…」并把底部归类栏挤掉。
        let loading = self
            .clip_reader
            .as_ref()
            .map(|c| c.loading)
            .unwrap_or(false);
        let main_body: AnyElement = if loading && item_opt.is_none() {
            div()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(p.text_tertiary)
                .child("正在载入内容…")
                .into_any_element()
        } else if let Some(err) = self.clip_reader.as_ref().and_then(|c| c.error.clone()) {
            div()
                .flex_1()
                .h_full()
                .p(px(32.))
                .text_size(px(13.))
                .text_color(p.danger)
                .child(format!("加载失败：{err}"))
                .into_any_element()
        } else if let Some(item) = item_opt.clone() {
            if item.kind == ItemKind::Article {
                if snapshot_mode {
                    self.render_snapshot_body(&item, window, cx).into_any_element()
                } else {
                    self.render_article_body(&item, window, cx).into_any_element()
                }
            } else if item.kind == ItemKind::Video {
                self.render_video_body(&item, window, cx).into_any_element()
            } else {
                self.render_clipped_image_body(&item, cx)
            }
        } else {
            div().flex_1().h_full().into_any_element()
        };

        main_row = main_row.child(main_body);

        if is_article && anno_open {
            if let Some(item) = item_opt.clone() {
                let overlay = self
                    .clip_reader
                    .as_ref()
                    .map(|c| c.anno_mode == Some(AnnoDrawerMode::Overlay))
                    .unwrap_or(false);
                main_row =
                    main_row.child(self.render_annotations_sidebar(&item, overlay, window, cx));
            }
        }
        #[cfg(feature = "devtools")]
        if !(is_article && anno_open) {
            // 抽屉卸载后清空矩形探针，避免下一次读取到上一帧残留的抽屉位置。
            self.devtools_hub.rects.reader_anno_drawer.set(None);
        }

        outer = outer.child(main_row);

        // 切条目但仍在预处理图片时，保留上一篇正文并压一条 2px 进度线，
        // 让用户知道点击已生效；绝对定位不占布局高度，不会引发二次跳动。
        if loading && item_opt.is_some() {
            outer = outer.child(
                div()
                    .absolute()
                    .top(px(52.))
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(p.accent),
            );
        }

        // ---------- 底部常驻快捷归类栏（标签 + 文件夹） ----------
        if let Some(item) = item_opt {
            outer = outer.child(self.render_reader_bottom_bar(&item, window, cx));
        }

        if let Some((text, offset, left_side)) = hover_tip {
            let mut bubble = div()
                .absolute()
                .top(px(54.))
                .px(px(8.))
                .py(px(4.))
                .rounded(px(6.))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .shadow(pill_shadow(p.is_dark))
                .text_size(px(11.5))
                .line_height(relative(1.25))
                .text_color(p.text)
                .child(text);
            bubble = if left_side {
                bubble.left(px(offset))
            } else {
                bubble.right(px(offset))
            };
            outer = outer.child(bubble);
        }

        // ---------- 归档二次确认气泡（锚定顶栏归档按钮） ----------
        if archive_confirm_open && !is_archived {
            let tools = visible_reader_tools(source_url.is_some(), is_article);
            let slot = tools.len().saturating_sub(1)
                - tools
                    .iter()
                    .position(|key| *key == "rp:archive")
                    .unwrap_or(0);
            let pane_w = crate::overlay_pos::pane_width(
                self.viewport_w,
                if self.clip_focus_mode {
                    0.0
                } else {
                    self.sidebar_spring.value.max(0.0)
                },
                if self.clip_focus_mode {
                    0.0
                } else {
                    self.content_w
                },
                if self.inspector_state.collapsed() {
                    0.0
                } else {
                    self.inspector_spring.value.max(0.0)
                },
            );
            let right = (tip_base + slot as f32 * 34.0)
                .min(pane_w - 216.0 - 8.0)
                .max(8.0);
            let cancel_hover = self.hover_value("rp:archive-cancel");
            let ok_hover = self.hover_value("rp:archive-ok");
            let bubble = v_flex()
                .id("rp:archive-confirm")
                .absolute()
                .top(px(56.))
                .right(px(right))
                .w(px(216.))
                .p(px(12.))
                .gap(px(10.))
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .shadow(popup_shadow(p.is_dark))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                // 点外即取消：气泡开着时绝不以任何隐式路径归档。
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    if let Some(clip) = &mut this.clip_reader {
                        clip.archive_confirm_open = false;
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(p.text)
                        .child("归档这篇？"),
                )
                .child(
                    h_flex()
                        .justify_end()
                        .gap(px(6.))
                        .child(
                            text_button(&p, "rp:archive-cancel", TextButtonKind::Secondary, cancel_hover)
                                .h(px(26.))
                                .px(px(10.))
                                .text_size(px(12.))
                                .cursor_pointer()
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target("rp:archive-cancel", if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    if let Some(clip) = &mut this.clip_reader {
                                        clip.archive_confirm_open = false;
                                    }
                                    cx.notify();
                                }))
                                .child("取消"),
                        )
                        .child(
                            text_button(&p, "rp:archive-ok", TextButtonKind::Primary, ok_hover)
                                .h(px(26.))
                                .px(px(10.))
                                .text_size(px(12.))
                                .cursor_pointer()
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target("rp:archive-ok", if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.toggle_clip_archive(cx);
                                }))
                                .child("归档"),
                        ),
                );
            outer = outer.child(bubble);
        }

        // ---------- 排版设置弹层 ----------
        if is_article && typo_open {
            outer = outer.child(self.render_typography_popover(cx));
        }

        #[cfg(feature = "devtools")]
        {
            outer = outer.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.reader_pane.clone(),
            ));
        }

        outer
    }

    /// 「纯净阅读 | 网页快照」分段切换：材质与侧栏空间切换同一套 seg 槽底 / 滑块
    /// token（凹槽 + 描边 + 内阴影；滑块瓷片 + 描边 + 投影），底座随切换缓出平移、
    /// 文字颜色与滑块同相过渡；尺寸与交互保持原样。
    fn reader_view_mode_toggle(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let current = self
            .clip_reader
            .as_ref()
            .map(|c| c.view_mode)
            .unwrap_or(ReaderViewMode::Clean);
        let slide = self.reader_seg_slide.value(Instant::now());
        let mut seg = h_flex()
            .relative()
            .p(px(2.))
            .gap(px(2.))
            .rounded(px(10.))
            .bg(crate::palette::seg_trough(&p))
            .border_1()
            .border_color(crate::palette::seg_trough_border(&p))
            .shadow(seg_trough_shadow(p.is_dark));
        #[cfg(feature = "devtools")]
        {
            seg = seg.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.reader_seg.clone(),
            ));
        }
        for (ix, (id, label, value)) in [
            ("rvm:clean", "纯净阅读", ReaderViewMode::Clean),
            ("rvm:snapshot", "网页快照", ReaderViewMode::Snapshot),
        ]
        .into_iter()
        .enumerate()
        {
            let active = current == value;
            // 等宽分段是共享滑块百分比定位的结构前提；两个标签同为四字，视觉宽度不变。
            let mut tab = div()
                .id(id)
                .relative()
                .flex_1()
                .px(px(10.))
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(crate::palette::concentric_radius(10.0, 2.0)))
                .text_size(px(12.))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if ix == 0 {
                    crate::palette::mix(p.text, p.text_secondary, slide)
                } else {
                    crate::palette::mix(p.text_secondary, p.text, slide)
                })
                .cursor_pointer();
            // 滑块必须先画：它是绝对定位底色层，排在文字之后会把标签盖成水洗色。
            if ix == 0 {
                tab = tab.child(seg_slide_thumb(&p, slide, 2, 2.0, 10.0));
            }
            tab = tab.child(label).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_reader_view_mode(value, cx);
            }));
            seg = seg.child(tab);
        }
        seg
    }

    /// 网页快照宿主区域：用 `canvas` 探针把精确 bounds 交给内嵌 WebView，
    /// WebView 自己作为原生子窗口覆盖在上面（GPUI 不画它）。
    fn render_snapshot_body(
        &mut self,
        _item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let supported = crate::snapshot_webview::supported();
        let state = self.snapshot_webview.state();
        let sink = self.snapshot_webview.viewport_sink();
        let scale = window.scale_factor();

        // 底色与纯净阅读一致，WebView 尚未铺满时不会闪白。
        let mut host = div()
            .flex_1()
            .h_full()
            .relative()
            .bg(p.canvas)
            .overflow_hidden();

        let probe_sink = sink.clone();
        let probe = canvas(
            move |bounds, window, _cx| {
                let next = (
                    bounds.origin.x.as_f32(),
                    bounds.origin.y.as_f32(),
                    bounds.size.width.as_f32(),
                    bounds.size.height.as_f32(),
                    scale,
                );
                if probe_sink.get() != next {
                    probe_sink.set(next);
                    // 任一次布局变化都补一帧：快捷键收起批注栏、最大化/还原、拖拽松手
                    // 都不会触发 GPUI 连续重绘，不补帧的话原生子窗口会停在旧尺寸盖住内容。
                    // 下一帧值相同就不再请求，天然只多一帧。
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .size_full();
        host = host.child(probe);

        match &state {
            crate::snapshot_webview::SnapshotState::Ready => {
                match self.snapshot_webview.frozen_backdrop() {
                    crate::snapshot_webview::FrozenBackdrop::None => host,
                    crate::snapshot_webview::FrozenBackdrop::Image {
                        image,
                        size: (w, h),
                    } => host.child(
                        img(image)
                            .absolute()
                            .top_0()
                            .left_0()
                            .w(px(w))
                            .h(px(h)),
                    ),
                    crate::snapshot_webview::FrozenBackdrop::Fallback => host.child(
                        v_flex()
                            .absolute()
                            .inset_0()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .child(icon_el(IconName::Globe, 24., p.text_tertiary))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(p.text_tertiary)
                                    .child("浮层展开中，关闭后恢复网页快照"),
                            ),
                    ),
                }
            }
            crate::snapshot_webview::SnapshotState::Creating => host.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(p.text_secondary)
                            .child("正在加载离线网页快照…"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .child("首次加载需要启动系统 WebView 组件"),
                    ),
            ),
            crate::snapshot_webview::SnapshotState::Failed(message) => {
                let reason = if supported {
                    message.clone()
                } else {
                    "当前平台未启用内嵌快照，可用系统浏览器查看".to_string()
                };
                host.child(
                    v_flex()
                        .absolute()
                        .inset_0()
                        .items_center()
                        .justify_center()
                        .child(icon_el(IconName::Globe, 30., p.text_tertiary))
                        .child(
                            div()
                                .mt(px(8.))
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_secondary)
                                .child("无法内嵌显示这篇网页快照"),
                        )
                        .child(
                            div()
                                .mt(px(4.))
                                .max_w(px(420.))
                                .text_size(px(11.5))
                                .text_color(p.text_tertiary)
                                .child(reason),
                        )
                        .child(self.snapshot_open_external_button(cx)),
                )
            }
            crate::snapshot_webview::SnapshotState::Idle => host.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.5))
                    .text_color(p.text_tertiary)
                    .child("准备离线快照…"),
            ),
        }
    }

    /// 「在浏览器打开离线快照」按钮（初始化失败/平台不支持时的温和降级）。
    fn snapshot_open_external_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        div()
            .id("snapshot:open-external")
            .mt(px(12.))
            .px(px(14.))
            .h(px(30.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(8.))
            .bg(p.raised)
            .border_1()
            .border_color(p.divider)
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text)
            .cursor_pointer()
            .child(icon_el(IconName::ExternalLink, 14., p.text_secondary))
            .child("在浏览器打开离线快照")
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(path) = this
                    .clip_reader
                    .as_ref()
                    .and_then(|c| c.snapshot.clone())
                {
                    this.bg.send(Job::OpenPath(path));
                    this.show_notice("已在浏览器打开离线快照".into());
                }
                cx.notify();
            }))
    }

    /// 切换阅读区呈现方式；切回纯净阅读时宿主会隐藏并卸载，空闲 30s 后释放子进程。
    pub(crate) fn set_reader_view_mode(
        &mut self,
        mode: ReaderViewMode,
        cx: &mut Context<Self>,
    ) {
        let Some(clip) = &mut self.clip_reader else {
            return;
        };
        if clip.view_mode == mode {
            return;
        }
        if mode == ReaderViewMode::Snapshot && clip.snapshot.is_none() {
            return;
        }
        clip.view_mode = mode;
        // 切换渲染层时旧浮层一律作废：划词气泡/排版弹层/底部分组都不是快照页的元素，
        // 留着会被原生子窗口盖住或错位。
        clip.pending_sel = None;
        clip.sel_popover_pos = None;
        clip.typography_open = false;
        clip.archive_confirm_open = false;
        clip.bottom_folder_open = false;
        // 分段共享滑块与模式同源：从当前动画位置接力（快速连点可中途反向）；
        // 系统要求减少动态效果时直接落位。
        let slide_target = if mode == ReaderViewMode::Snapshot {
            1.0
        } else {
            0.0
        };
        self.reader_seg_slide
            .set(slide_target, cx.reduce_motion(), Instant::now());
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    fn render_article_body(
        &mut self,
        item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        // 目录刻度条贴阅读区左缘；窄窗为目录卡预留左槽，正文列右移。
        let (pane_w, max_w, side_pad, compact, pane_x0) = self.reader_pane_geometry();
        let font_size = self.settings.reader_font_size.clamp(13, 22) as f32;
        let line_height = (self.settings.reader_line_height.clamp(145, 215) as f32) / 100.0;

        // 标题区与正文共用同一对内边距：正文列拉满面板（滚动条贴右缘），
        // 两者内容盒都靠这对内边距还原成原居中 max_w 列的几何。
        let (pad_l, pad_r) = reader_column_pads(pane_w, max_w, side_pad);
        // 图片版位按内容列宽固化；列宽明显变化（改排版宽度、开关批注栏、缩放窗口）
        // 时防抖重建一次版位扩展，图片不越界且块高稳定。
        let content_w = (pane_w - pad_l - pad_r).max(0.0);
        self.maybe_reschedule_reader_width_rebuild(content_w, cx);
        let dir = self.clip_reader.as_ref().and_then(|c| c.dir.clone());
        let tv_state = self.clip_reader.as_ref().and_then(|c| c.tv_state.clone());

        // TextView 的滚轮滚动由 ScrollBounce 直接改滚动锚，不触发 ListState 的
        // scroll_handler；每帧读一次逻辑滚动位置，把目录高亮对齐到首个可见块。
        if let Some(tv) = &tv_state {
            let top = tv.read(cx).list_state().logical_scroll_top().item_ix;
            let mut changed = false;
            if let Some(clip) = &mut self.clip_reader {
                clip.last_scroll_top = Some(top);
                let next = clip.toc.iter().rposition(|entry| entry.block_ix <= top);
                if next != clip.toc_current {
                    clip.toc_current = next;
                    changed = true;
                }
            }
            if changed {
                #[cfg(feature = "devtools")]
                {
                    self.dev_dirty = true;
                }
                cx.notify();
            }
        }

        // 兜底同步一次选区（解决快拖/双击在 paint 之后才写出 selected_source_range 的帧差）
        if let Some(clip) = &mut self.clip_reader {
            if clip.sync_sel_frames > 0 {
                clip.sync_sel_frames -= 1;
                window.request_animation_frame();
            }
        }
        if let Some(tv) = &tv_state {
            let (is_sel, src_range, text) = {
                let s = tv.read(cx);
                (s.is_selecting(), s.selected_source_range(), s.selected_text())
            };
            if !is_sel {
                if let Some(range) = src_range {
                    if range.start < range.end {
                        if let Some(clip) = &mut self.clip_reader {
                            // 选区源偏移是展示串坐标系（含缩进前缀），存高亮前映射回正文偏移。
                            let source_range = clip.indent_map.to_source(range.clone());
                            let fallback = clip
                                .markdown
                                .as_deref()
                                .and_then(|m| m.get(source_range.clone()))
                                .unwrap_or("");
                            let quote = if !text.trim().is_empty() {
                                text.trim().to_string()
                            } else {
                                fallback.trim().to_string()
                            };
                            if !quote.is_empty() && source_range.start < source_range.end {
                                clip.pending_sel = Some(PendingSelection {
                                    start: source_range.start,
                                    end: source_range.end,
                                    quote,
                                });
                            }
                        }
                    }
                }
            }
        }

        let source_line = clip_source_line(item);
        let source_url_for_click = item.source_url.clone();
        let source_url_for_links = item.source_url.clone();
        let failed_count = item.failed_images.len();

        let mut col = v_flex()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .items_center()
            .overflow_hidden();

        // 标题与元信息区（不随滚动丢弃层级，紧凑置顶）；宽度与正文共用 pad_l/pad_r。
        let mut head_box = v_flex()
            .w_full()
            .pl(px(pad_l))
            .pr(px(pad_r))
            .pt(px(22.))
            .pb(px(12.))
            .gap(px(6.))
            .flex_shrink_0()
            .child(
                div()
                    .text_size(px((font_size + 7.0).min(26.0)))
                    .line_height(relative(1.35))
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.text)
                    .child(item.title.clone()),
            );

        if !source_line.is_empty() {
            let mut src_el = h_flex()
                .id("rp:source-line")
                .gap(px(6.))
                .items_center()
                .text_size(px(12.5))
                .text_color(p.text_tertiary)
                .child(source_line);
            if let Some(u) = source_url_for_click {
                src_el = src_el
                    .cursor_pointer()
                    .hover(|s| s.text_color(p.accent))
                    .child(icon_el(IconName::ExternalLink, 11., p.text_tertiary))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.bg.send(Job::OpenUrl(u.clone()));
                        cx.notify();
                    }));
            }
            head_box = head_box.child(src_el);
        }

        if failed_count > 0 && !item.failed_images_dismissed {
            let dismiss_id = item.id.clone();
            head_box = head_box.child(
                h_flex()
                    .mt(px(4.))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(8.))
                    .bg(alpha_mul(rgb(0xF59E0B).into(), 0.12))
                    .gap(px(6.))
                    .items_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(0xB45309))
                            .child(format!(
                                "提示：有 {failed_count} 张外链图片未能本地化（正文以占位图显示）"
                            )),
                    )
                    .child(
                        div()
                            .id("rp:failed-images-dismiss")
                            .ml(px(2.))
                            .w(px(18.))
                            .h(px(18.))
                            .rounded(px(9.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(alpha_mul(rgb(0xB45309).into(), 0.14)))
                            .child(icon_el(IconName::X, 10., rgb(0xB45309).into()))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                // 立即从当前界面收起提示条，并持久记住用户已关闭。
                                if let Some(clip) = &mut this.clip_reader {
                                    if let Some(current) = &mut clip.item {
                                        if current.id == dismiss_id {
                                            current.failed_images.clear();
                                            current.failed_images_dismissed = true;
                                        }
                                    }
                                }
                                this.bg.send(Job::Patch {
                                    id: dismiss_id.clone(),
                                    patch: Patch {
                                        clear_failed_images: true,
                                        ..Default::default()
                                    },
                                });
                                cx.notify();
                            })),
                    ),
            );
        }

        #[cfg(feature = "devtools")]
        {
            head_box = head_box.child(crate::devtools::content_width_probe(
                self.devtools_hub.rects.reader_article_col.clone(),
            ));
        }

        // Quiet 同步状态：失联与待推只用小提示条，不弹大模态。
        if let Some(doc) = item.quiet_doc.clone() {
            let lost = self.quiet_lost.contains(&item.id);
            let pending = doc.pending.len();
            let amber: Hsla = rgb(0xB45309).into();
            if lost {
                let relink_id = item.id.clone();
                let unlink_id = item.id.clone();
                let relink_h = self.hover_value("rp:quiet-relink");
                let unlink_h = self.hover_value("rp:quiet-unlink");
                head_box = head_box.child(
                    h_flex()
                        .mt(px(4.))
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(px(8.))
                        .bg(alpha_mul(rgb(0xF59E0B).into(), 0.12))
                        .gap(px(4.))
                        .items_center()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(amber)
                                .child("Quiet 文档已失联（被删除或改名）"),
                        )
                        .child(
                            text_button(
                                &p,
                                "rp:quiet-relink",
                                TextButtonKind::Secondary,
                                relink_h,
                            )
                            .h(px(22.))
                            .px(px(8.))
                            .cursor_pointer()
                            .child("重新关联")
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("rp:quiet-relink", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_quiet_export_dialog(vec![relink_id.clone()], window, cx);
                                this.begin_quiet_relink(cx);
                                cx.notify();
                            })),
                        )
                        .child(
                            text_button(
                                &p,
                                "rp:quiet-unlink",
                                TextButtonKind::Secondary,
                                unlink_h,
                            )
                            .h(px(22.))
                            .px(px(8.))
                            .cursor_pointer()
                            .child("解除关联")
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("rp:quiet-unlink", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.bg.send(Job::QuietUnlink {
                                    id: unlink_id.clone(),
                                });
                                cx.notify();
                            })),
                        ),
                );
            } else if pending > 0 {
                let retry_id = item.id.clone();
                let retry_h = self.hover_value("rp:quiet-retry");
                head_box = head_box.child(
                    h_flex()
                        .mt(px(4.))
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(px(8.))
                        .bg(alpha_mul(rgb(0xF59E0B).into(), 0.12))
                        .gap(px(4.))
                        .items_center()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(amber)
                                .child(format!("{pending} 条批注待推送到 Quiet")),
                        )
                        .child(
                            text_button(&p, "rp:quiet-retry", TextButtonKind::Secondary, retry_h)
                                .h(px(22.))
                                .px(px(8.))
                                .cursor_pointer()
                                .child("立即重试")
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(
                                        "rp:quiet-retry",
                                        if *h { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.bg.send(Job::QuietPushNotes {
                                        id: retry_id.clone(),
                                        enqueue: Vec::new(),
                                    });
                                    cx.notify();
                                })),
                        ),
                );
            }
        }

        col = col.child(head_box);

        // 正文舞台：目录刻度条覆盖在阅读区左缘，不随正文滚动。
        let mut body = v_flex()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .items_center()
            .overflow_hidden();

        // 状态化虚拟滚动 Markdown 正文（高亮条已移至窗口根层 absolute 悬浮，彻底零抖动）
        if let Some(state) = tv_state {
            // 图片版位扩展与 TextView 的 image_source 共用同一份来源解析：
            // 预处理映射优先（动图首帧、超大静态图副本、远程图占位图都走这里；
            // 远程地址必须命中，否则会落到 GPUI 的 NullHttpClient 变成空白）。
            let (image_overrides, tv_extensions) = self
                .clip_reader
                .as_ref()
                .map(|c| (c.image_overrides.clone(), c.tv_extensions.clone()))
                .unwrap_or_default();
            let image_resolver = crate::reader_images::ReaderImageResolver::new(
                dir.clone(),
                image_overrides,
            );
            let base_url = source_url_for_links.clone();
            // 行内代码芯片：底色/圆角/内边距走应用 token（p.hover + RADIUS_CHIP），
            // 等宽字形由渲染器默认取主题 mono 族；明暗两套随主题自动生效。
            let tv_style = TextViewStyle::default().paragraph_gap(rems(0.95));
            let chip_style = inline_code_chip_style(&p);
            let font_family =
                resolve_reader_font(&self.settings.reader_font, available_fonts(cx));
            // 滚动条（TextView 内建）画在 TextView 自身右缘：列拉满面板让滚动条贴住
            // 阅读面板右缘；左右内边距保持正文排版宽度与居中列一致（内边距进 padding box，
            // 不影响 inset_0 覆盖的滚动条槽位）。内边距与标题区共用同一计算。
            let reader_view = div()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .pb(px(28.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        // 只响应正文列内的按下：左右留白点按不写拖选锚点、不清旧悬浮条。
                        let lx = ev.position.x.as_f32() - pane_x0;
                        if lx < pad_l || lx > pane_w - pad_r {
                            return;
                        }
                        // 记录拖选起点并收起旧悬浮条
                        if let Some(c) = &mut this.clip_reader {
                            c.sel_anchor_pos = Some(ev.position);
                            if c.pending_sel.is_some() || c.sel_popover_pos.is_some() {
                                c.pending_sel = None;
                                c.sel_popover_pos = None;
                                cx.notify();
                            }
                        }
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseUpEvent, _window, cx| {
                        // 计算选区上方居中锚点，并安排 2 帧后置同步以读取 paint 后的选区范围
                        if let Some(c) = &mut this.clip_reader {
                            let anchor = c.sel_anchor_pos.unwrap_or(ev.position);
                            let mid_x = (anchor.x.as_f32() + ev.position.x.as_f32()) * 0.5;
                            let top_y = anchor.y.as_f32().min(ev.position.y.as_f32());
                            c.sel_popover_pos = Some(point(px(mid_x), px(top_y)));
                            c.sync_sel_frames = c.sync_sel_frames.max(2);
                        }
                        cx.notify();
                    }),
                )
                .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| {
                    // 正文滚动时自动收起悬浮标注条，避免与选区错位漂移
                    if let Some(c) = &mut this.clip_reader {
                        if c.pending_sel.is_some() {
                            c.pending_sel = None;
                            c.sel_popover_pos = None;
                            cx.notify();
                        }
                    }
                }))
                .child({
                    let tv = TextView::new(&state)
                        .scrollable(true)
                        .selectable(true)
                        .style(tv_style)
                        .inline_code_style(chip_style)
                        .code_block_actions(crate::ui::reader_blocks::code_block_actions())
                        .markdown_extensions(
                            tv_extensions.unwrap_or_else(crate::math::extensions),
                        )
                        .size_full()
                        .pl(px(pad_l))
                        .pr(px(pad_r))
                        .text_size(px(font_size))
                        .line_height(relative(line_height))
                        .image_source(move |uri: &SharedUri| image_resolver.source(uri.as_ref()))
                        .on_link_click(move |url: &SharedString, _, _, cx| {
                            if let Some(target) = resolve_link_url(url.as_ref(), base_url.as_deref())
                            {
                                cx.open_url(&target);
                            }
                        });
                    // 字体预设：选中的字族当前平台缺失时 resolve 返回 None，静默沿用默认字体。
                    if let Some(family) = font_family {
                        tv.font_family(family)
                    } else {
                        tv
                    }
                });
            body = body.child(reader_view);
        }

        if let Some(toc) = self.render_toc(compact, cx) {
            body = body.child(toc);
        }
        col = col.child(body);

        col
    }

    /// 阅读区左缘刻度条：悬停时原位展开为目录卡；刻度、卡片与高亮共用同一份正文解析结果。
    fn render_toc(&mut self, compact: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        const ITEM_H: f32 = 30.0;
        const CARD_PAD: f32 = 6.0;

        let p = self.palette;
        let clip = self.clip_reader.as_ref()?;
        if clip.toc.is_empty() {
            return None;
        }
        let toc = clip.toc.clone();
        let current = clip.toc_current;
        let open = clip.toc_open();

        let card_w = if compact { 168.0 } else { 240.0 };
        let max_card_h = (self.viewport_h - 260.0).clamp(200.0, 460.0);
        let card_h = ((toc.len() as f32) * ITEM_H + CARD_PAD * 2.0).min(max_card_h);
        // 标题很多时间距同步收缩：整列高度绝不超过阅读区可用高度（不设硬下限，避免溢出）。
        let max_rail_h = (self.viewport_h - 300.0).clamp(140.0, 460.0);
        let (tick_slot, rail_h) = toc_tick_layout(toc.len(), max_rail_h);

        let idle = alpha_mul(p.text, 0.14);
        let active = p.text;

        let mut rail = v_flex().id("toc:rail").relative().w(px(28.)).h(px(rail_h));
        for (ix, entry) in toc.iter().enumerate() {
            let len = match entry.level {
                1 => 20.0,
                2 => 14.0,
                _ => 9.0,
            };
            let is_current = current == Some(ix);
            let tick = div()
                .id(format!("toc:tick:{ix}"))
                .h(px(tick_slot))
                .w_full()
                .flex()
                .items_center()
                .cursor_pointer()
                .child(
                    div()
                        .w(px(len))
                        .h(px(2.0))
                        .rounded(px(1.0))
                        .bg(if is_current { active } else { idle }),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(clip) = &mut this.clip_reader {
                        clip.toc_pinned = !clip.toc_pinned;
                        clip.toc_dismissed = false;
                    }
                    #[cfg(feature = "devtools")]
                    {
                        this.dev_dirty = true;
                    }
                    cx.notify();
                }));
            rail = rail.child(tick);
        }

        let mut list = v_flex()
            .id("toc:list")
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar();
        for (ix, entry) in toc.iter().enumerate() {
            let is_current = current == Some(ix);
            let indent = match entry.level {
                2 => 14.0,
                3 => 28.0,
                _ => 0.0,
            };
            let mut row = div()
                .id(format!("toc:item:{ix}"))
                .relative()
                // 行高随标题折行自适应：固定行高会把第二行文字压到下一条目上。
                .min_h(px(ITEM_H))
                .py(px(3.0))
                .w_full()
                .flex_shrink_0()
                .pl(px(8.0 + indent))
                .pr(px(8.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(px(12.5))
                .text_color(if is_current { p.accent } else { p.text_secondary })
                .when(is_current, |d| d.font_weight(FontWeight::MEDIUM))
                .when(!is_current, |d| d.hover(|s| s.bg(alpha_mul(p.hover, 0.8))))
                .child(
                    div()
                        .min_w(px(0.))
                        // 最多两行，超出在第二行末省略；不能只靠单行截断——
                        // 截断后的文本在换行布局里仍可能再折行，撑破固定行高。
                        .line_clamp(2)
                        .text_ellipsis()
                        .child(entry.title.clone()),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.toc_goto(ix, cx);
                }));
            #[cfg(feature = "devtools")]
            if ix == 0 {
                row = row.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.toc_first_item.clone(),
                ));
            }
            list = list.child(row);
        }

        let card = v_flex()
            .id("toc:card")
            .relative()
            .w_full()
            .h(px(card_h))
            .rounded(px(12.0))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .p(px(CARD_PAD))
            .child(list);
        #[cfg(feature = "devtools")]
        let card = card.child(crate::devtools::rect_probe(
            self.devtools_hub.rects.toc_panel.clone(),
        ));

        let (zone_w, zone_h) = if open {
            (card_w, card_h)
        } else {
            (28.0, rail_h)
        };
        let mut zone = div()
            .id("toc:zone")
            .w(px(zone_w))
            .h(px(zone_h))
            .flex_shrink_0()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if let Some(clip) = &mut this.clip_reader {
                    clip.toc_hovered = *hovered;
                    clip.toc_dismissed = false;
                }
                #[cfg(feature = "devtools")]
                {
                    this.dev_dirty = true;
                }
                cx.notify();
            }))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if let Some(clip) = &mut this.clip_reader {
                    if clip.toc_pinned || clip.toc_hovered {
                        clip.toc_pinned = false;
                        clip.toc_hovered = false;
                        clip.toc_dismissed = true;
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_dirty = true;
                        }
                        cx.notify();
                    }
                }
            }));
        zone = if open {
            zone.child(card)
        } else {
            #[cfg(feature = "devtools")]
            let rail = rail.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.toc_rail.clone(),
            ));
            zone.child(rail)
        };

        Some(
            div()
                .absolute()
                .left(px(10.))
                .top(px(12.))
                .w(px(card_w))
                .flex()
                .flex_col()
                .items_start()
                .child(zone)
                .into_any_element(),
        )
    }

    /// 点击目录：把对应标题滚到视口顶部并乐观高亮，滚动回调随后校准。
    fn toc_goto(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(clip) = &mut self.clip_reader else {
            return;
        };
        let Some(entry) = clip.toc.get(ix).cloned() else {
            return;
        };
        clip.toc_current = Some(ix);
        let tv = clip.tv_state.clone();
        if let Some(tv) = tv {
            // 直接按块下标把标题对齐到视口顶部：reveal_range 只保证「可见」，
            // 从下方点的标题会停在屏幕底部，不符合目录跳转的预期。
            let list = tv.read(cx).list_state().clone();
            list.scroll_to(gpui_kit::ListOffset {
                item_ix: entry.block_ix,
                offset_in_item: px(0.),
            });
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 窗口根层悬浮划词标注条（Cubox 风格双层紧凑胶囊：上层 5 色点 + 下层高亮/批注/复制，零页面抖动）。
    pub fn render_selection_popover(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if self.space != crate::AppSpace::Clips {
            return None;
        }
        if self.quiet_dialog.is_some()
            || self.dialog.is_some()
            || self.settings_tab.is_some()
            || self.welcome.is_some()
        {
            return None;
        }
        let clip = self.clip_reader.as_ref()?;
        if clip.view_mode == ReaderViewMode::Snapshot {
            return None;
        }
        let sel_snap = clip.pending_sel.clone()?;
        let active_color = clip.active_hl_color.clone();
        let active_dot = highlight_dot_hsla(&active_color);
        let p = self.palette;

        let pop_w = 176.0f32;
        let pop_h = 78.0f32;
        let sb = if self.clip_focus_mode {
            0.0
        } else {
            self.sidebar_spring.value.max(0.0)
        };
        let feed = if self.clip_focus_mode {
            0.0
        } else {
            self.content_w
        };
        let reader_left = sb + feed;
        let fallback_x = reader_left + ((self.viewport_w - reader_left) * 0.5).max(120.0);
        let anchor = clip
            .sel_popover_pos
            .unwrap_or_else(|| point(px(fallback_x), px(150.0)));

        // 026：优先放在选区上方，放不下自动翻到下方，并避开阅读顶栏与底部快捷栏。
        let view = crate::overlay_pos::Rect::new(
            reader_left,
            52.0,
            (self.viewport_w - reader_left).max(1.0),
            (self.viewport_h - 52.0 - 72.0).max(90.0),
        );
        let placed = crate::overlay_pos::place(
            crate::overlay_pos::Rect::new(anchor.x.as_f32(), anchor.y.as_f32(), 0.0, 20.0),
            (pop_w, pop_h),
            view,
            crate::overlay_pos::Side::Top,
        );
        let left = placed.x;
        let top = placed.y;

        let sel_hl = sel_snap.clone();
        let sel_note = sel_snap.clone();
        let active_for_hl = active_color.clone();
        let active_for_note = active_color.clone();
        let quote_copy = sel_snap.quote.clone();

        // 上层：5 色圆点胶囊
        let color_pill = h_flex()
            .h(px(34.))
            .px(px(10.))
            .gap(px(9.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .items_center()
            .children(HL_COLORS.iter().map(|(key, _label, hex)| {
                let color_key = *key;
                let is_active = active_color == color_key;
                let sel_c = sel_snap.clone();
                div()
                    .id(format!("rp:hl-pick:{color_key}"))
                    .w(px(18.))
                    .h(px(18.))
                    .rounded(px(9.))
                    .bg(rgb(*hex))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(is_active, |d| {
                        d.child(
                            div()
                                .w(px(6.))
                                .h(px(6.))
                                .rounded(px(3.))
                                .bg(p.raised),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.create_highlight_from_pending(
                                sel_c.clone(),
                                color_key,
                                false,
                                window,
                                cx,
                            );
                        }),
                    )
            }));

        // 下层：高亮 / 批注 / 复制 / 关闭 图标胶囊
        let action_pill = h_flex()
            .h(px(36.))
            .px(px(6.))
            .gap(px(4.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .items_center()
            .child(
                div()
                    .id("rp:hl-quick")
                    .w(px(32.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::Highlighter, 15., active_dot))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.create_highlight_from_pending(
                                sel_hl.clone(),
                                &active_for_hl,
                                false,
                                window,
                                cx,
                            );
                        }),
                    ),
            )
            .child(
                div()
                    .id("rp:hl-note")
                    .w(px(32.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::Pencil, 14.5, p.text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.create_highlight_from_pending(
                                sel_note.clone(),
                                &active_for_note,
                                true,
                                window,
                                cx,
                            );
                        }),
                    ),
            )
            .child(div().w(px(1.)).h(px(16.)).bg(p.divider))
            .child(
                div()
                    .id("rp:hl-copy")
                    .w(px(32.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::Copy, 14., p.text_secondary))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            cx.write_to_clipboard(ClipboardItem::new_string(quote_copy.clone()));
                            if let Some(c) = &mut this.clip_reader {
                                c.pending_sel = None;
                                c.sel_popover_pos = None;
                            }
                            this.show_notice("已复制选中文本".into());
                            cx.notify();
                        }),
                    ),
            )
            .child(
                div()
                    .id("rp:hl-dismiss")
                    .w(px(28.))
                    .h(px(26.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .hover(|s| s.bg(p.hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::X, 13., p.text_tertiary))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if let Some(c) = &mut this.clip_reader {
                                c.pending_sel = None;
                                c.sel_popover_pos = None;
                                if let Some(tv) = c.tv_state.clone() {
                                    tv.update(cx, |s, cx| s.clear_selection(cx));
                                }
                            }
                            cx.notify();
                        }),
                    ),
            );

        Some(
            v_flex()
                .absolute()
                .left(px(left))
                .top(px(top))
                .gap(px(5.))
                .items_start()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(color_pill)
                .child(action_pill),
        )
    }

    /// 视频条目的阅读区：已下载走内嵌播放器（Windows WebView2），未下载显示封面与下载四态。
    fn render_video_body(
        &mut self,
        item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let id = item.id.clone();
        let ready_state = self.clip_reader.as_ref().and_then(|c| c.video.clone());
        let ready = ready_state.as_ref().is_some_and(|video| video.ready);
        let ready_file = ready_state.as_ref().and_then(|video| video.file.clone());
        // 拷出渲染所需的全部下载态，避免与后续 `&mut self` 取缩略图冲突。
        let dl_state = self
            .video_dl
            .get(&id)
            .map(|dl| (dl.percent(), dl.phase, dl.cancelling, dl.downloaded, dl.total));
        let fail = self.video_dl_fail.get(&id).cloned();
        let platform = video_platform_label(item);
        let is_xhs = item
            .source_url
            .as_deref()
            .and_then(fullfold_core::video::detect_platform)
            .as_deref()
            == Some("xiaohongshu");
        let has_session = self.bridge.as_ref().is_some_and(|bridge| bridge.has_video_session());
        let source_url = item.source_url.clone();
        let thumb = self.thumb_for(&id, 1024);

        // 播放区高度跟随阅读栏宽度（16:9），窗口再大也不铺满整页。
        let pane_w = crate::overlay_pos::pane_width(
            self.viewport_w,
            if self.clip_focus_mode {
                0.0
            } else {
                self.sidebar_spring.value.max(0.0)
            },
            if self.clip_focus_mode {
                0.0
            } else {
                self.content_w
            },
            if self.inspector_state.collapsed() {
                0.0
            } else {
                self.inspector_spring.value.max(0.0)
            },
        );
        let player_h = ((pane_w - 56.0).min(880.0) * 9.0 / 16.0).clamp(200.0, 500.0);

        let mut col = v_flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .p(px(28.))
            .gap(px(14.))
            .items_center()
            .overflow_y_scrollbar();

        // 标题 + 来源 + 元信息
        let mut head = v_flex()
            .w_full()
            .max_w(px(900.))
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(item.title.clone()),
            );
        let mut meta_parts: Vec<String> = Vec::new();
        if let Some(platform) = platform.clone() {
            meta_parts.push(platform);
        }
        if item.duration_ms > 0 {
            meta_parts.push(duration_label(item.duration_ms));
        }
        if ready && item.width > 0 && item.height > 0 {
            meta_parts.push(format!("{}×{}", item.width, item.height));
        }
        if ready && item.bytes > 0 {
            meta_parts.push(crate::video_intake::bytes_label(item.bytes));
        } else if !ready {
            meta_parts.push(match item.expected_bytes {
                Some(bytes) => format!("预计 {}", crate::video_intake::bytes_label(bytes)),
                None => "大小未知".to_string(),
            });
        }
        if !meta_parts.is_empty() {
            head = head.child(
                div()
                    .text_size(px(12.5))
                    .text_color(p.text_tertiary)
                    .child(meta_parts.join(" · ")),
            );
        }
        if let Some(url) = source_url {
            let site = site_name(Some(&url)).unwrap_or_else(|| url.clone());
            head = head.child(
                h_flex()
                    .id("rp:video-origin")
                    .gap(px(5.))
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .text_color(p.accent)
                    .child(site)
                    .child(icon_el(IconName::ExternalLink, 11., p.accent))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.bg.send(Job::OpenUrl(url.clone()));
                        cx.notify();
                    })),
            );
        }
        col = col.child(head);

        // ---------- 播放区 ----------
        let mut player = div()
            .id("rp:video-player")
            .w_full()
            .max_w(px(900.))
            .h(px(player_h))
            .relative()
            .rounded(px(12.))
            .bg(hsla(0., 0., 0.03, 1.))
            .border_1()
            .border_color(p.card_border)
            .overflow_hidden();

        // 封面帧垫底：播放器创建/遮挡/未下载时都靠它保持画面稳定。
        if let Some(path) = thumb.clone() {
            player = player.child(
                img(path)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(px(crate::palette::inner_border_radius(12.0, 1.0)))
                    .object_fit(ObjectFit::Cover),
            );
        } else {
            player = player.child(
                v_flex()
                    .absolute()
                    .inset_0()
                    .items_center()
                    .justify_center()
                    .child(icon_el(IconName::Video, 30., hsla(0., 0., 1., 0.45))),
            );
        }

        if ready && crate::snapshot_webview::video_webview_supported() {
            // 原生播放器子窗口覆盖在 canvas 探针上；GPUI 只负责量尺寸。
            let sink = self.snapshot_webview.viewport_sink();
            let scale = window.scale_factor();
            let probe_sink = sink.clone();
            let probe = canvas(
                move |bounds, window, _cx| {
                    let next = (
                        bounds.origin.x.as_f32(),
                        bounds.origin.y.as_f32(),
                        bounds.size.width.as_f32(),
                        bounds.size.height.as_f32(),
                        scale,
                    );
                    if probe_sink.get() != next {
                        probe_sink.set(next);
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .size_full();
            player = player.child(probe);
            match self.snapshot_webview.state() {
                crate::snapshot_webview::SnapshotState::Ready => {}
                crate::snapshot_webview::SnapshotState::Creating => {
                    player = player.child(video_scrim_text(&p, "正在准备播放器…", false));
                }
                crate::snapshot_webview::SnapshotState::Failed(message) => {
                    player = player.child(video_scrim_text(
                        &p,
                        &format!("无法内嵌播放：{message}"),
                        true,
                    ));
                }
                crate::snapshot_webview::SnapshotState::Idle => {
                    player = player.child(video_scrim_text(&p, "准备播放器…", false));
                }
            }
        } else if ready {
            // macOS：AVPlayer 宿主桩，先用系统播放器兜底（未验证，交付标注）。
            player = player.child(video_scrim_text(
                &p,
                "macOS 内置播放暂未开放，可用系统播放器打开",
                false,
            ));
        } else if let Some((percent, phase, cancelling, downloaded, total)) = dl_state {
            let text = if cancelling {
                "正在取消…".to_string()
            } else if phase == "remux" {
                "封装转码中…".to_string()
            } else {
                match percent {
                    Some(percent) => format!(
                        "{percent}% · {} / {}",
                        crate::video_intake::bytes_label(downloaded),
                        total
                            .map(crate::video_intake::bytes_label)
                            .unwrap_or_else(|| "未知大小".to_string())
                    ),
                    None => format!(
                        "下载中 · {}",
                        crate::video_intake::bytes_label(downloaded)
                    ),
                }
            };
            player = player.child(video_scrim_text(&p, &text, false));
        } else {
            // 未下载：封面中央给唯一主操作，状态条里不再重复。
            let hover = self.hover_value("video:dl-main");
            let main_id = id.clone();
            let main_tip = match item.expected_bytes {
                Some(bytes) => format!(
                    "下载视频（预计 {}）· 点击开始",
                    crate::video_intake::bytes_label(bytes)
                ),
                None => "下载视频（大小未知）· 点击开始".to_string(),
            };
            player = player.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        text_button(&p, "video:dl-main", TextButtonKind::Primary, hover)
                            .h(px(34.))
                            .px(px(16.))
                            .text_size(px(13.))
                            .cursor_pointer()
                            .tooltip(tip_bubble(main_tip, p))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("video:dl-main", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.start_video_download(main_id.clone(), cx);
                            }))
                            .child(
                                h_flex()
                                    .gap(px(6.))
                                    .items_center()
                                    .child(icon_el(IconName::Download, 13., hsla(0., 0., 1., 0.95)))
                                    .child("下载视频"),
                            ),
                    ),
            );
        }
        col = col.child(player);

        // ---------- 状态条：左状态文本，右动作 ----------
        let status_text = if let Some((percent, phase, cancelling, downloaded, total)) = dl_state {
            if cancelling {
                "正在取消下载…".to_string()
            } else if phase == "remux" {
                "下载完成，正在封装转码…".to_string()
            } else {
                match percent {
                    Some(percent) => format!(
                        "下载中 {percent}% · {}{}",
                        crate::video_intake::bytes_label(downloaded),
                        total
                            .map(|total| format!(
                                " / {}",
                                crate::video_intake::bytes_label(total)
                            ))
                            .unwrap_or_default()
                    ),
                    None => format!(
                        "下载中 · {}",
                        crate::video_intake::bytes_label(downloaded)
                    ),
                }
            }
        } else if ready {
            "已下载，可离线播放".to_string()
        } else if fail.is_some() {
            "下载失败".to_string()
        } else {
            "尚未下载 · 下载后可在本机离线观看".to_string()
        };
        let mut actions = h_flex().gap(px(6.)).items_center();
        if let Some((_, _, cancelling, ..)) = dl_state {
            if !cancelling {
                let cancel_id = id.clone();
                let hover = self.hover_value("video:cancel");
                actions = actions.child(
                    text_button(&p, "video:cancel", TextButtonKind::Secondary, hover)
                        .h(px(28.))
                        .px(px(11.))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .tooltip(tip_bubble("取消当前下载", p))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("video:cancel", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.cancel_video_download(&cancel_id, cx);
                        }))
                        .child("取消下载"),
                );
            }
        } else if let Some(_reason) = &fail {
            let hover = self.hover_value("video:retry");
            let retry_id = id.clone();
            actions = actions.child(
                text_button(&p, "video:retry", TextButtonKind::Primary, hover)
                    .h(px(28.))
                    .px(px(11.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .tooltip(tip_bubble("重新下载（上次失败）", p))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("video:retry", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.start_video_download(retry_id.clone(), cx);
                    }))
                    .child(
                        h_flex()
                            .gap(px(5.))
                            .items_center()
                            .child(icon_el(IconName::RefreshCw, 12., hsla(0., 0., 1., 0.95)))
                            .child("重试"),
                    ),
            );
        }
        if ready {
            if let Some(file) = ready_file {
                let hover = self.hover_value("video:system");
                actions = actions.child(
                    text_button(&p, "video:system", TextButtonKind::Secondary, hover)
                        .h(px(28.))
                        .px(px(11.))
                        .text_size(px(12.))
                        .cursor_pointer()
                        .tooltip(tip_bubble("用系统播放器打开", p))
                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                            this.set_hover_target("video:system", if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.bg.send(Job::OpenPath(file.clone()));
                            cx.notify();
                        }))
                        .child("用系统播放器打开"),
                );
            }
        }
        col = col.child(
            h_flex()
                .w_full()
                .max_w(px(900.))
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(12.))
                        .text_color(p.text_secondary)
                        .child(status_text),
                )
                .child(actions),
        );

        // 失败原因留在原处（重要错误不用会消失的提示）。
        if let Some(reason) = &fail {
            col = col.child(
                div()
                    .w_full()
                    .max_w(px(900.))
                    .p(px(10.))
                    .rounded(px(8.))
                    .bg(alpha_mul(p.danger, if p.is_dark { 0.14 } else { 0.08 }))
                    .text_size(px(12.))
                    .line_height(relative(1.5))
                    .text_color(p.danger)
                    .child(reason.clone()),
            );
        }

        // 小红书登录态说明：只在未下载且确有需要时出现，已就绪则给绿色状态。
        if is_xhs && !ready {
            col = col.child(
                h_flex()
                    .w_full()
                    .max_w(px(900.))
                    .gap(px(7.))
                    .items_start()
                    .child(
                        div()
                            .mt(px(4.))
                            .w(px(7.))
                            .h(px(7.))
                            .flex_shrink_0()
                            .rounded(px(4.))
                            .bg(if has_session {
                                hsla(142. / 360., 0.65, 0.45, 1.)
                            } else {
                                hsla(38. / 360., 0.85, 0.50, 1.)
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .line_height(relative(1.5))
                            .text_color(p.text_secondary)
                            .child(if has_session {
                                "已收到浏览器登录态，下载时将一次性使用（不落盘）。"
                            } else {
                                "小红书视频需要登录态：在浏览器登录小红书后，用扩展重新「存视频」并同意转交登录态，再回来下载。"
                            }),
                    ),
            );
        }

        if !item.note.trim().is_empty() {
            col = col.child(
                div()
                    .w_full()
                    .max_w(px(900.))
                    .p(px(12.))
                    .rounded(px(crate::palette::RADIUS_CARD))
                    .bg(p.subtle)
                    .text_size(px(13.))
                    .line_height(relative(1.6))
                    .text_color(p.text_secondary)
                    .child(item.note.clone()),
            );
        }

        col.into_any_element()
    }

    fn render_clipped_image_body(&mut self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        // 动图（GIF/WebP/APNG/AVIF）大图页只用静态 1024 首帧缩略图，避免 GPUI 全帧解码。
        let original = if crate::is_animated_ext(&item.ext) {
            None
        } else {
            self.original_for_preview(&item.id)
        };
        let orig = preferred_reader_image(
            &item.ext,
            original,
            self.thumb_for(&item.id, 1024),
            self.thumb_for(&item.id, 512),
        );
        let source_url = item.source_url.clone();
        let id = item.id.clone();

        let mut col = v_flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .p(px(28.))
            .gap(px(14.))
            .items_center()
            .overflow_y_scrollbar();

        // 标题与来源
        let mut head = v_flex()
            .w_full()
            .max_w(px(780.))
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(item.title.clone()),
            );
        if let Some(url) = source_url {
            let site = site_name(Some(&url)).unwrap_or_else(|| url.clone());
            head = head.child(
                h_flex()
                    .id("rp:img-origin")
                    .gap(px(5.))
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .text_color(p.accent)
                    .child(site)
                    .child(icon_el(IconName::ExternalLink, 11., p.accent))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.bg.send(Job::OpenUrl(url.clone()));
                        cx.notify();
                    })),
            );
        }
        col = col.child(head);

        // 图片本体（点击或按空格进全屏缩放灯箱）
        let img_box = div()
            .id("rp:img-preview")
            .w_full()
            .max_w(px(780.))
            .min_h(px(240.))
            .max_h(px(560.))
            .rounded(px(12.))
            .bg(p.subtle)
            .border_1()
            .border_color(p.card_border)
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if let Some(ix) = this.items.iter().position(|i| i.id == id) {
                    this.open_preview_with_window(ix, window);
                    cx.notify();
                }
            }))
            .children(orig.map(|path| {
                img(path)
                    .max_w_full()
                    .max_h(px(540.))
                    .rounded(px(12.))
                    .object_fit(ObjectFit::Contain)
            }));
        col = col.child(img_box);

        if !item.note.trim().is_empty() {
            col = col.child(
                div()
                    .w_full()
                    .max_w(px(780.))
                    .p(px(12.))
                    .rounded(px(crate::palette::RADIUS_CARD))
                    .bg(p.subtle)
                    .text_size(px(13.))
                    .line_height(relative(1.6))
                    .text_color(p.text_secondary)
                    .child(item.note.clone()),
            );
        }

        col.into_any_element()
    }

    fn render_annotations_sidebar(
        &mut self,
        item: &Item,
        overlay: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let editing_id = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.editing_hl.as_ref().map(|(id, _, _)| id.clone()));
        let editing_input = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.editing_hl.as_ref().map(|(_, inp, _)| inp.clone()));

        let mut panel = v_flex()
            .relative()
            .w(px(ANNO_DRAWER_W))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .border_l_1()
            .border_color(p.divider)
            .overflow_hidden();
        if overlay {
            // 窗口放不下「可读正文 + 并排抽屉」：贴右缘覆盖为浮层，
            // 阴影沿用现有浮层 token，正文保持满宽、不再被挤压。
            panel = panel
                .absolute()
                .top_0()
                .right_0()
                .shadow(pill_shadow(p.is_dark));
        }

        panel = panel.child(
            h_flex()
                .h(px(40.))
                .px(px(12.))
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(p.divider)
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(format!("划词标注（{}）", item.highlights.len())),
                )
                .child(
                    div()
                        .id("rp:anno-copy-all")
                        .px(px(7.))
                        .h(px(22.))
                        .rounded(px(crate::palette::RADIUS_CONTROL))
                        .bg(p.hover)
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(px(11.))
                        .text_color(p.text_secondary)
                        .child("复制全部")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.copy_all_highlights_md(cx);
                        })),
                ),
        );

        let mut list = v_flex()
            .id("rp:anno-list")
            .flex_1()
            .min_h(px(0.))
            .p(px(10.))
            .gap(px(8.))
            .overflow_y_scrollbar();

        if item.highlights.is_empty() {
            list = list.child(
                div()
                    .pt(px(24.))
                    .px(px(8.))
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child("在左侧正文中拖动选中任意文字，松手即可选择颜色高亮并添加批注。"),
            );
        } else {
            for hl in &item.highlights {
                let hl_id = hl.id.clone();
                let hl_id_click = hl.id.clone();
                let hl_id_edit = hl.id.clone();
                let hl_id_del = hl.id.clone();
                let hl_note_init = hl.note.clone();
                let is_editing = editing_id.as_deref() == Some(hl.id.as_str());
                let dot = highlight_dot_hsla(&hl.color);

                let mut card = v_flex()
                    .id(format!("rp:hl-card:{hl_id}"))
                    .p(px(10.))
                    .gap(px(6.))
                    .rounded(px(crate::palette::RADIUS_CARD))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.border)
                    .child(
                        h_flex()
                            .id(format!("rp:hl-jump:{hl_id}"))
                            .gap(px(6.))
                            .items_start()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.reveal_highlight(&hl_id_click, cx);
                            }))
                            .child(
                                div()
                                    .mt(px(3.))
                                    .w(px(3.))
                                    .h(px(24.))
                                    .rounded(px(2.))
                                    .bg(dot)
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    // 抽屉是固定宽度：引文必须能在卡内换行，不能把卡片撑出面板。
                                    .min_w(px(0.))
                                    .text_size(px(12.5))
                                    .line_height(relative(1.5))
                                    .text_color(p.text)
                                    .child(hl.quote.clone()),
                            ),
                    );

                if is_editing {
                    if let Some(inp) = &editing_input {
                        card = card.child(Input::new(inp).small());
                    }
                } else if !hl.note.trim().is_empty() {
                    card = card.child(
                        div()
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .bg(p.subtle)
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child(hl.note.clone()),
                    );
                }

                // 底部操作行：换色点 + 批注 + 删除
                let mut actions = h_flex().gap(px(6.)).items_center().justify_between();
                let mut dots = h_flex().gap(px(5.)).items_center();
                for (ckey, _, hex) in HL_COLORS {
                    let hid = hl.id.clone();
                    let active = hl.color == ckey;
                    dots = dots.child(
                        div()
                            .id(format!("rp:hl-recolor:{hid}:{ckey}"))
                            .w(px(12.))
                            .h(px(12.))
                            .rounded(px(6.))
                            .bg(rgb(hex))
                            .when(active, |d| d.border_2().border_color(p.text))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.update_highlight_color(&hid, ckey, cx);
                            })),
                    );
                }
                actions = actions.child(dots).child(
                    h_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .id(format!("rp:hl-edit:{hl_id}"))
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .hover(|s| s.text_color(p.accent))
                                .cursor_pointer()
                                .child(if hl.note.is_empty() { "批注" } else { "改批注" })
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.start_edit_highlight_note(
                                        hl_id_edit.clone(),
                                        hl_note_init.clone(),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            div()
                                .id(format!("rp:hl-del:{hl_id}"))
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .hover(|s| s.text_color(p.danger))
                                .cursor_pointer()
                                .child("删除")
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.delete_highlight(&hl_id_del, cx);
                                })),
                        ),
                );
                card = card.child(actions);
                list = list.child(card);
            }
        }

        let mut panel = panel.child(list);
        #[cfg(feature = "devtools")]
        {
            panel = panel.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.reader_anno_drawer.clone(),
            ));
        }
        panel
    }

    fn render_reader_bottom_bar(
        &mut self,
        item: &Item,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let id = item.id.clone();
        let tag_input = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.tag_input.as_ref().map(|(inp, _)| inp.clone()));
        let folder_open = self
            .clip_reader
            .as_ref()
            .map(|c| c.bottom_folder_open)
            .unwrap_or(false);

        let folder_label = if item.folders.is_empty() {
            "未分类".to_string()
        } else {
            item.folders
                .iter()
                .filter_map(|fid| self.folders.iter().find(|f| &f.id == fid))
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>()
                .join("、")
        };

        let mut tags_row = h_flex().flex_1().min_w(px(0.)).gap(px(5.)).items_center();
        for tag in item.tags.iter().take(6) {
            let t = tag.clone();
            let id_rm = id.clone();
            tags_row = tags_row.child(
                h_flex()
                    .id(format!("rp:btag:{t}"))
                    .h(px(22.))
                    .px(px(7.))
                    .gap(px(4.))
                    .rounded(px(crate::palette::RADIUS_PILL))
                    .bg(p.subtle)
                    .items_center()
                    .text_size(px(11.5))
                    .text_color(p.text_secondary)
                    .child(format!("#{t}"))
                    .child(
                        div()
                            .id(format!("rp:btag-x:{t}"))
                            .cursor_pointer()
                            .child(icon_el(IconName::X, 10., p.text_tertiary))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.bg.send(Job::Patch {
                                    id: id_rm.clone(),
                                    patch: Patch {
                                        remove_tags: vec![t.clone()],
                                        ..Default::default()
                                    },
                                });
                                cx.notify();
                            })),
                    ),
            );
        }

        if let Some(inp) = tag_input {
            tags_row = tags_row.child(div().w(px(150.)).child(Input::new(&inp).small()));
        } else {
            // 与检查器标签区的「+」胶囊钮同形态，不再单独用文字链。
            tags_row = tags_row.child(
                div()
                    .id("rp:add-tag-btn")
                    .w(px(24.))
                    .h(px(24.))
                    .rounded(px(12.))
                    .bg(p.subtle)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(icon_el(IconName::Plus, 12., p.text_secondary))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.start_bottom_tag_input(window, cx);
                    })),
            );
        }

        let mut bar = h_flex()
            .relative()
            .h(px(38.))
            .px(px(16.))
            .gap(px(10.))
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(p.divider)
            .bg(p.canvas)
            .child(tags_row)
            .child(
                h_flex()
                    .id("rp:folder-btn")
                    .h(px(24.))
                    .px(px(8.))
                    .gap(px(5.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .items_center()
                    .hover(|s| s.bg(p.hover))
                    .child(icon_el(IconName::Folder, 13., p.text_tertiary))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child(folder_label),
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(c) = &mut this.clip_reader {
                            c.bottom_folder_open = !c.bottom_folder_open;
                        }
                        cx.notify();
                    })),
            );

        if folder_open {
            let item_folders = item.folders.clone();
            let folders = self.folders.clone();
            let folder_rows = folders.len();
            let mut pop = v_flex()
                .w_full()
                .p(px(6.))
                .gap(px(2.))
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .shadow(popup_shadow(p.is_dark))
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

            if folders.is_empty() {
                pop = pop.child(
                    div()
                        .p(px(8.))
                        .text_size(px(12.))
                        .text_color(p.text_tertiary)
                        .child("暂无文件夹，可在左侧栏新建"),
                );
            } else {
                for f in folders {
                    let has = item_folders.contains(&f.id);
                    let fid = f.id.clone();
                    let id_f = id.clone();
                    pop = pop.child(
                        h_flex()
                            .id(format!("rp:fpick:{}", f.id))
                            .h(px(28.))
                            .flex_shrink_0()
                            .px(px(8.))
                            .gap(px(7.))
                            .rounded(px(6.))
                            .bg(if has { p.accent_soft } else { transparent() })
                            .hover(|s| s.bg(p.hover))
                            .items_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::Folder, 13., folder_color(&f.id)))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(12.5))
                                    .text_color(p.text)
                                    .text_ellipsis()
                                    .child(f.name.clone()),
                            )
                            .when(has, |d| d.child(icon_el(IconName::Check, 13., p.accent)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                let patch = if has {
                                    Patch {
                                        remove_folders: vec![fid.clone()],
                                        ..Default::default()
                                    }
                                } else {
                                    Patch {
                                        add_folders: vec![fid.clone()],
                                        ..Default::default()
                                    }
                                };
                                this.bg.send(Job::Patch {
                                    id: id_f.clone(),
                                    patch,
                                });
                                cx.notify();
                            })),
                    );
                }
            }
            // 绝对定位必须留在 Scrollable 外层：滚动层在文档流里，直接挂绝对定位会被裁掉。
            // 短列表不挂滚动，只有内容超过 260px 才限高。
            let natural = 12.0 + list_natural_height(folder_rows.max(1), 28.0, 2.0);
            let body: AnyElement = if natural > 260.0 {
                pop.max_h(px(260.))
                    .overflow_y_scrollbar()
                    .id(SharedString::from("rp:fpick-scroll"))
                    .into_any_element()
            } else {
                pop.into_any_element()
            };
            bar = bar.child(
                div()
                    .absolute()
                    .right(px(12.))
                    .bottom(px(42.))
                    .w(px(220.))
                    .child(body),
            );
        }

        bar
    }

    fn render_typography_popover(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let fs = self.settings.reader_font_size;
        let lh = self.settings.reader_line_height;
        let rw = self.settings.reader_width.clone();
        let font = self.settings.reader_font.clone();
        let indent = self.settings.reader_indent;

        // 026：弹层挂在阅读区自己的相对容器里，必须用阅读区本地宽度定位；
        // 三栏模式下若误用整窗宽度会飞出 overflow_hidden 右侧。
        let vh = self.viewport_h;
        let sidebar = if self.clip_focus_mode {
            0.0
        } else {
            self.sidebar_spring.value.max(0.0)
        };
        let feed = if self.clip_focus_mode {
            0.0
        } else {
            self.content_w
        };
        let inspector = if self.inspector_state.collapsed() {
            0.0
        } else {
            self.inspector_spring.value.max(0.0)
        };
        let pane_w = crate::overlay_pos::pane_width(
            self.viewport_w,
            sidebar,
            feed,
            inspector,
        );
        let controls = if cfg!(target_os = "macos") {
            14.0
        } else {
            14.0 + crate::WINDOW_CONTROLS_W
        };
        let desired_x = (pane_w - controls - 90.0 - 236.0).max(16.0);
        let view = crate::overlay_pos::Rect::new(
            0.0,
            52.0,
            pane_w,
            (vh - 52.0 - 72.0).max(120.0),
        );
        let placed = crate::overlay_pos::clamp_into((desired_x, 56.0), (236.0, 340.0), view);
        let max_h = placed.max_height.unwrap_or_else(|| {
            crate::overlay_pos::height_from(view, placed.y).max(120.0)
        });

        // 圆角壳只负责外壳（圆角 / 边框 / 阴影 / 内边距）；内容超高时由内层视口滚动。
        // 直接把 `overflow_y_scrollbar` 挂在圆角壳上会让 Scrollable 的矩形视口
        // 把外壳自身的底边圆角与阴影裁平（menu_panel 同款修法）。
        let inner_max = (max_h - 24.0).max(120.0);
        let mut rows = v_flex().w_full().gap(px(10.)).child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child(format!("字号 {fs}px")),
                    )
                    .child(
                        h_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .id("rp:fs-dec")
                                    .w(px(28.))
                                    .h(px(24.))
                                    .rounded(px(crate::palette::RADIUS_CONTROL))
                                    .bg(p.subtle)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .child("A-")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.settings.reader_font_size =
                                            this.settings.reader_font_size.saturating_sub(1).max(13);
                                        this.save_preferences();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("rp:fs-inc")
                                    .w(px(28.))
                                    .h(px(24.))
                                    .rounded(px(crate::palette::RADIUS_CONTROL))
                                    .bg(p.subtle)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .child("A+")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.settings.reader_font_size =
                                            (this.settings.reader_font_size + 1).min(22);
                                        this.save_preferences();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child("行距"),
                    )
                    .child(
                        h_flex().gap(px(4.)).children(
                            [(155u32, "紧凑"), (175, "舒适"), (200, "宽松")].into_iter().map(
                                |(v, lbl)| {
                                    let active = lh == v;
                                    div()
                                        .id(format!("rp:lh:{v}"))
                                        .px(px(7.))
                                        .h(px(24.))
                                        .rounded(px(crate::palette::RADIUS_CONTROL))
                                        .bg(if active { p.accent_soft } else { p.subtle })
                                        .text_size(px(11.5))
                                        .text_color(if active {
                                            p.accent
                                        } else {
                                            p.text_secondary
                                        })
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .child(lbl)
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            this.settings.reader_line_height = v;
                                            this.save_preferences();
                                            cx.notify();
                                        }))
                                },
                            ),
                        ),
                    ),
            )
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.text_secondary)
                            .child("版宽"),
                    )
                    .child(
                        h_flex().gap(px(4.)).children(
                            [("narrow", "窄"), ("medium", "中"), ("wide", "宽")]
                                .into_iter()
                                .map(|(v, lbl)| {
                                    let active = rw == v;
                                    div()
                                        .id(format!("rp:rw:{v}"))
                                        .px(px(9.))
                                        .h(px(24.))
                                        .rounded(px(6.))
                                        .bg(if active { p.accent_soft } else { p.subtle })
                                        .text_size(px(11.5))
                                        .text_color(if active {
                                            p.accent
                                        } else {
                                            p.text_secondary
                                        })
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .child(lbl)
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            this.settings.reader_width = v.to_string();
                                            this.save_preferences();
                                            cx.notify();
                                        }))
                                }),
                        ),
                    ),
            );

        // 字体预设：点选立即预览；选中态按预设记，平台缺字时由渲染侧静默回退。
        rows = rows.child(
            h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.text_secondary)
                        .child("字体"),
                )
                .child(
                    h_flex().gap(px(4.)).children(
                        READER_FONT_PRESETS.into_iter().map(|(v, lbl)| {
                            let active = font == v;
                            div()
                                .id(format!("rp:font:{v}"))
                                .px(px(7.))
                                .h(px(24.))
                                .rounded(px(crate::palette::RADIUS_CONTROL))
                                .bg(if active { p.accent_soft } else { p.subtle })
                                .text_size(px(11.5))
                                .text_color(if active { p.accent } else { p.text_secondary })
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .child(lbl)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.set_reader_font(v, cx);
                                }))
                        }),
                    ),
                ),
        );

        // 首行缩进开关：默认关；开启后正文段首缩进两字，与字号/行距/版宽/字体同组持久化。
        rows = rows.child(
            h_flex()
                .id("rp:indent")
                .justify_between()
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_reader_indent(!indent, cx);
                }))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.text_secondary)
                        .child("首行缩进"),
                )
                .child(toggle_switch(&p, indent)),
        );

        let panel = v_flex()
            .w_full()
            .max_h(px(max_h))
            .p(px(12.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                rows.max_h(px(inner_max))
                    .overflow_y_scrollbar()
                    .id(SharedString::from("rp:typo-scroll")),
            );

        // overflow_y_scrollbar 会包一层 Scrollable；绝对定位必须放在外层包装上，
        // 否则滚动层本身仍在文档流里，弹层会被裁成不可见。
        div()
            .absolute()
            .left(px(placed.x))
            .top(px(placed.y))
            .w(px(236.))
            .child(panel)
    }
}

/// 阅读器来源行的站点名：x.com / twitter.com 统一显示简洁的 `X`，其余保持主机名。
pub(crate) fn clip_source_site(url: Option<&str>) -> Option<String> {
    // 与 main.rs 的 site_name 共用同一份品牌白名单，避免阅读区与列表卡口径不一致。
    site_name(url)
}

/// 来源行日期：ISO 时间戳压成 `YYYY-MM-DD`，已经是简短日期的保持原样。
pub(crate) fn clip_source_date(raw: Option<&str>) -> Option<String> {
    let value = raw.map(str::trim).filter(|value| !value.is_empty())?;
    let date = value.split(['T', ' ']).next().unwrap_or(value);
    let bytes = date.as_bytes();
    let iso_date = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit());
    if iso_date {
        return Some(date.to_string());
    }
    Some(value.to_string())
}

pub(crate) fn clip_source_line(item: &Item) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(site) = clip_source_site(item.source_url.as_deref()) {
        parts.push(site);
    }
    if let Some(author) = item
        .author
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(author.to_string());
    }
    if let Some(date) = clip_source_date(item.published_at.as_deref()) {
        parts.push(date);
    }
    if item.reading_min > 0 {
        parts.push(format!("{} 分钟", item.reading_min));
    }
    parts.join(" · ")
}

/// 批注输入框：回车与失焦都必须提交，避免未按回车的草稿丢失。
pub(crate) fn note_commits_on(event: &InputEvent) -> bool {
    matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur)
}

/// 正文加载完成后的等待门：只有确实存在需要现解码的图片
/// （动图首帧，或超 2048px 且未命中缓存的本地静态大图）才等后台处理；
/// 普通图文文章直接首帧渲染，不再闪「正在载入内容…」。
fn reader_wait_frames(plan: &crate::reader_frames::HydratePlan) -> bool {
    matches!(plan, crate::reader_frames::HydratePlan::Pending)
}

/// 把正文里仍未本地化的远程图片补记到 `failed_images`（按原始地址去重）。
///
/// 桌面端没有网络图片加载器（`NullHttpClient`），远程图只会显示为可见占位图；
/// 记入失败列表后，顶部的「N 张外链图片未本地化」提示才能如实反映正文里的图片。
/// 返回本次新增的条数。
pub(crate) fn record_remote_images(failed: &mut Vec<String>, markdown: &str) -> usize {
    let mut added = 0;
    for url in crate::reader_frames::collect_remote_image_targets(markdown) {
        if failed.iter().any(|seen| seen.trim() == url) {
            continue;
        }
        failed.push(url);
        added += 1;
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn note_draft_commits_on_enter_and_blur_only() {
        assert!(note_commits_on(&InputEvent::Blur));
        assert!(note_commits_on(&InputEvent::PressEnter { secondary: false, shift: false }));
        assert!(!note_commits_on(&InputEvent::Change));
        assert!(!note_commits_on(&InputEvent::Focus));
    }

    #[::core::prelude::v1::test]
    fn highlight_resync_waits_until_parsed_source_matches_markdown() {
        let md = "第一段\n\n第二段";
        // 挂载时解析尚未提交：渲染源为空，不能拿空源做区间映射。
        assert!(!highlight_resync_ready(true, "", md));
        // 解析提交后渲染源与正文一致：需要补同步一次。
        assert!(highlight_resync_ready(true, md, md));
        assert!(!highlight_resync_ready(false, md, md), "已同步过不重复触发");
        assert!(!highlight_resync_ready(true, "别的正文", md));
        assert!(!highlight_resync_ready(true, "", ""));
    }

    #[::core::prelude::v1::test]
    fn reader_seg_uses_space_switch_tokens() {
        let light = crate::palette::Palette::light();
        let dark = crate::palette::Palette::dark();
        // 滑块与槽底和侧栏空间切换共用 seg_thumb / seg_trough token（瓷片 + 细描边 +
        // 凹槽），旧实现是 p.raised 实底 + pill_shadow，两者必须可区分。
        assert!((crate::palette::seg_thumb(&light).a - 0.92).abs() < 0.01, "浅色滑块应为 92% 瓷白");
        assert!((crate::palette::seg_thumb(&dark).a - 0.22).abs() < 0.01, "深色滑块为 22% 白");
        assert!((crate::palette::seg_thumb_border(&light).a - 0.08).abs() < 0.01);
        assert!((crate::palette::seg_thumb_border(&dark).a - 0.18).abs() < 0.01);
        assert_ne!(crate::palette::seg_thumb(&light), light.raised);
        assert_ne!(crate::palette::seg_thumb(&dark), dark.raised);
        // 槽底必须用凹槽 token，不能退回 subtle 平底。
        assert_ne!(crate::palette::seg_trough(&light), light.subtle);
        assert_ne!(crate::palette::seg_trough(&dark), dark.subtle);
        // 滑块圆角与槽底同心：外 10 − 内边距 2。
        assert_eq!(crate::palette::concentric_radius(10.0, 2.0), 8.0);
    }

    fn bare_item(id: &str) -> Item {
        Item {
            id: id.to_string(),
            title: "测试条目".into(),
            note: String::new(),
            tags: Vec::new(),
            folders: Vec::new(),
            favorite: false,
            kind: ItemKind::Article,
            status: ItemStatus::Filed,
            added_at: 0,
            original_filename: "article.md".into(),
            ext: "md".into(),
            bytes: 0,
            width: 0,
            height: 0,
            sha256: String::new(),
            palette: Vec::new(),
            source_path: None,
            source_url: None,
            author: None,
            published_at: None,
            excerpt: None,
            reading_min: 0,
            duration_ms: 0,
            expected_bytes: None,
            cover: None,
            inline_images: Vec::new(),
            site_icon: None,
            render: None,
            read: false,
            read_progress: 0.0,
            highlights: Vec::new(),
            failed_images: Vec::new(),
            failed_images_dismissed: false,
            deleted_at: None,
            quiet_doc: None,
        }
    }

    #[::core::prelude::v1::test]
    fn patch_target_is_the_rendered_item_during_transition() {
        // 切条目过渡期：clip.id 已排队指向新条目 B，屏幕上仍是旧条目 A。
        // 高亮/批注/标签等基于 item 数据的写回必须落在 A 上，不能拿 clip.id 错写 B。
        let mut clip = ClipReaderState::loading("cap_new".into());
        assert_eq!(clip.displayed_item_id(), None, "尚无展示内容时没有写回目标");
        clip.item = Some(bare_item("cap_old"));
        assert_ne!(clip.id, clip.item.as_ref().unwrap().id);
        assert_eq!(
            clip.displayed_item_id().map(String::as_str),
            Some("cap_old"),
            "过渡期写回目标必须取正在展示的 item.id"
        );
        // 新条目数据就绪、展示切换完成后两者自然一致。
        clip.id = "cap_old".into();
        assert_eq!(clip.displayed_item_id(), Some(&clip.id));
    }

    #[::core::prelude::v1::test]
    fn reader_wait_frames_skips_plain_articles_and_waits_for_oversized_static_images() {
        let base = test_temp_dir("wait-frames");
        let dir = base.join("files");
        let cache = base.join("cache");
        std::fs::create_dir_all(&dir).expect("mkdir");
        write_test_jpeg(&dir.join("inline.jpg"), 1200, 800);
        write_test_jpeg(&dir.join("cover.jpg"), 2400, 1200);

        // 普通图文（无动图、无超大图）：直接首帧渲染，不进入等待门。
        let plain = "![a](inline.jpg)\n\n正文";
        let plan = crate::reader_frames::plan(plain, &dir, &cache);
        assert!(!reader_wait_frames(&plan));

        // 正文含 >2048px 的本地静态大图：必须先等后台缩放。
        let huge = "![cover](cover.jpg)";
        let plan = crate::reader_frames::plan(huge, &dir, &cache);
        assert!(reader_wait_frames(&plan));

        // 缓存就绪后不再等待，避免每次打开都闪一次载入白屏。
        let _ = crate::reader_frames::hydrate(huge, &dir, &cache);
        let plan = crate::reader_frames::plan(huge, &dir, &cache);
        assert!(!reader_wait_frames(&plan));
        let _ = std::fs::remove_dir_all(base);
    }

    #[::core::prelude::v1::test]
    fn remote_images_are_recorded_as_failed_and_never_silently_dropped() {
        let mut failed = vec!["https://images.example.com/seen.jpg".to_string()];
        let markdown = concat!(
            "![a](https://images.example.com/a.jpg)\n",
            "![b](https://images.example.com/seen.jpg)\n",
            "![c](https://images.example.com/a.jpg)\n",
            "![local](files/inline/a.jpg)\n",
        );
        // 只补记新的远程地址；已由后台报告过的地址不重复计数。
        assert_eq!(record_remote_images(&mut failed, markdown), 1);
        assert_eq!(failed.len(), 2);
        assert!(failed.iter().any(|u| u == "https://images.example.com/a.jpg"));
        // 重复扫描（补丁回包后重算）保持稳定。
        assert_eq!(record_remote_images(&mut failed, markdown), 0);
        assert_eq!(failed.len(), 2);

        // 远程图片同时要有可见占位图，不能静默交给 GPUI 变空白。
        let base = test_temp_dir("remote-placeholder");
        let dir = base.join("files");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let map = crate::reader_frames::hydrate(markdown, &dir, &base.join("cache"));
        let placeholder = map
            .get("https://images.example.com/a.jpg")
            .expect("remote image must map to a placeholder");
        assert!(placeholder.is_file());
        let _ = std::fs::remove_dir_all(base);
    }

    fn test_temp_dir(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "fullfold-reader-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ))
    }

    fn write_test_jpeg(path: &std::path::Path, width: u32, height: u32) {
        let image = image::RgbImage::from_pixel(width, height, image::Rgb([120, 140, 160]));
        image.save(path).expect("write jpeg");
    }

    #[::core::prelude::v1::test]
    fn x_sites_show_a_single_letter_source_label() {
        assert_eq!(clip_source_site(Some("https://x.com/alice/status/1")).as_deref(), Some("X"));
        assert_eq!(
            clip_source_site(Some("https://mobile.twitter.com/alice/status/1")).as_deref(),
            Some("X")
        );
        assert_eq!(
            clip_source_site(Some("https://example.com/post")).as_deref(),
            Some("example.com")
        );
        assert_eq!(clip_source_site(Some("https://pro.x.com/alice/status/1")).as_deref(), Some("X"));
        // 普通文章页不能被误判成 X
        assert_eq!(
            clip_source_site(Some("https://developer.x.com/docs/1")).as_deref(),
            Some("developer.x.com")
        );
        assert_eq!(
            clip_source_site(Some("https://WWW.X.COM/alice/status/1")).as_deref(),
            Some("X")
        );
        assert_eq!(clip_source_site(None), None);
    }

    #[::core::prelude::v1::test]
    fn branded_sites_use_one_shared_source_label() {
        assert_eq!(
            clip_source_site(Some("https://unsplash.com/photos/a")).as_deref(),
            Some("Unsplash")
        );
        assert_eq!(
            clip_source_site(Some("https://images.unsplash.com/photo-1")).as_deref(),
            Some("Unsplash")
        );
        assert_eq!(
            clip_source_site(Some("https://www.xiaohongshu.com/explore/abc")).as_deref(),
            Some("小红书")
        );
        assert_eq!(
            clip_source_site(Some("https://xhslink.com/a1b2")).as_deref(),
            Some("小红书")
        );
        assert_eq!(
            clip_source_site(Some("https://www.bilibili.com/video/BV1xx")).as_deref(),
            Some("哔哩哔哩")
        );
        assert_eq!(
            clip_source_site(Some("https://b23.tv/abc")).as_deref(),
            Some("哔哩哔哩")
        );
        assert_eq!(
            clip_source_site(Some("https://m.bilibili.com/video/BV1xx")).as_deref(),
            Some("哔哩哔哩")
        );
        // 直播子域不在归档白名单内，保持原主机名
        assert_eq!(
            clip_source_site(Some("https://live.bilibili.com/1")).as_deref(),
            Some("live.bilibili.com")
        );
        // 微信公众号：只认内容域，后台/开放平台不套品牌名
        assert_eq!(
            clip_source_site(Some("https://mp.weixin.qq.com/s/AbCdEf123")).as_deref(),
            Some("微信公众号")
        );
        assert_eq!(
            clip_source_site(Some("https://mp.weixin.qq.com/s?__biz=MzA1&mid=1&idx=1&sn=x"))
                .as_deref(),
            Some("微信公众号")
        );
        assert_eq!(
            clip_source_site(Some("https://open.weixin.qq.com/connect/oauth2/authorize")).as_deref(),
            Some("open.weixin.qq.com")
        );
        assert_eq!(
            clip_source_site(Some("https://developers.weixin.qq.com/doc/")).as_deref(),
            Some("developers.weixin.qq.com")
        );
        // 仿冒子域不能命中
        assert_eq!(
            clip_source_site(Some("https://evil-mp.weixin.qq.com/s/abc")).as_deref(),
            Some("evil-mp.weixin.qq.com")
        );
    }

    #[::core::prelude::v1::test]
    fn iso_timestamps_render_as_a_plain_date() {
        assert_eq!(
            clip_source_date(Some("2026-12-06T09:12:33.000Z")).as_deref(),
            Some("2026-12-06")
        );
        assert_eq!(clip_source_date(Some("2026-12-06 09:12")).as_deref(), Some("2026-12-06"));
        assert_eq!(clip_source_date(Some("2026-12-06")).as_deref(), Some("2026-12-06"));
        assert_eq!(clip_source_date(Some("12月6日")).as_deref(), Some("12月6日"));
        assert_eq!(clip_source_date(Some("   ")), None);
    }

    #[::core::prelude::v1::test]
    fn resolves_relative_and_absolute_links() {
        assert_eq!(
            resolve_link_url("https://example.com/a", None).as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(
            resolve_link_url("/docs/1", Some("https://x.com/user/status/123")).as_deref(),
            Some("https://x.com/docs/1")
        );
        assert_eq!(
            resolve_link_url("sub.html", Some("https://example.com/blog/post")).as_deref(),
            Some("https://example.com/blog/sub.html")
        );
        assert_eq!(resolve_link_url("#section", Some("https://example.com")), None);
    }

    #[::core::prelude::v1::test]
    fn recovers_highlight_range_even_when_offsets_drift() {
        let md = "第一段文字。\n\n鼠标斜着移向子菜单时可以多等一下。\n";
        let exact_start = md.find("鼠标斜着").unwrap();
        let quote = "鼠标斜着移向子菜单时可以多等一下".to_string();
        let exact = Highlight {
            id: "h1".into(),
            start: exact_start,
            end: exact_start + quote.len(),
            quote: quote.clone(),
            color: "yellow".into(),
            note: String::new(),
            created_at: 0,
        };
        assert_eq!(
            resolve_highlight_source_range(md, &exact),
            Some(exact_start..exact_start + quote.len())
        );
        let drifted = Highlight {
            start: 0,
            end: 3,
            ..exact
        };
        assert_eq!(
            resolve_highlight_source_range(md, &drifted),
            Some(exact_start..exact_start + quote.len())
        );
    }

    fn hl(id: &str) -> Highlight {
        Highlight {
            id: id.into(),
            start: 0,
            end: 1,
            quote: "测".into(),
            color: "yellow".into(),
            note: String::new(),
            created_at: 0,
        }
    }

    #[::core::prelude::v1::test]
    fn reader_tool_slots_skip_absent_typography_buttons() {
        assert_eq!(
            visible_reader_tools(false, false),
            vec!["rp:share", "rp:archive", "rp:more", "rp:inspector"]
        );
        assert_eq!(
            visible_reader_tools(true, false),
            vec!["rp:origin", "rp:share", "rp:archive", "rp:more", "rp:inspector"]
        );
        let full = visible_reader_tools(true, true);
        assert_eq!(full.len(), 7);
        assert_eq!(full[4], "rp:archive");
        assert_eq!(full[5], "rp:more");
        assert_eq!(full[6], "rp:inspector");
    }

    #[::core::prelude::v1::test]
    fn animated_reader_image_never_uses_original() {
        let original = Some(std::path::PathBuf::from("loop.gif"));
        let thumb = Some(std::path::PathBuf::from("loop-thumb.jpg"));
        assert_eq!(
            preferred_reader_image("gif", original.clone(), thumb.clone(), None),
            thumb
        );
        assert_eq!(
            preferred_reader_image("webp", original.clone(), None, None),
            None
        );
        assert_eq!(
            preferred_reader_image("jpg", original.clone(), thumb.clone(), None),
            original
        );
        assert_eq!(
            preferred_reader_image("jpg", None, thumb.clone(), None),
            thumb
        );
    }

    #[::core::prelude::v1::test]
    fn highlight_history_undoes_and_redoes_add_note_delete() {
        let mut history = HighlightHistory::default();
        let empty: Vec<Highlight> = Vec::new();

        // 添加
        history.record(&empty);
        let mut one = vec![hl("a")];
        assert_eq!(history.undo(&one), Some(empty.clone()));
        one = history.redo(&empty).expect("redo add");
        assert_eq!(one.len(), 1);

        // 修改批注
        history.record(&one);
        let mut noted = one.clone();
        noted[0].note = "批注".into();
        assert_eq!(history.undo(&noted), Some(one.clone()));
        let restored = history.redo(&one).expect("redo note");
        assert_eq!(restored[0].note, "批注");

        // 删除
        history.record(&noted);
        let deleted: Vec<Highlight> = Vec::new();
        assert_eq!(history.undo(&deleted), Some(noted.clone()));
        assert_eq!(history.redo(&noted), Some(deleted));
    }

    #[::core::prelude::v1::test]
    fn highlight_history_new_edit_clears_redo_and_caps_depth() {
        let mut history = HighlightHistory::default();
        let empty: Vec<Highlight> = Vec::new();
        history.record(&empty);
        let _ = history.undo(&vec![hl("a")]);
        assert!(history.can_redo());
        history.record(&empty);
        assert!(!history.can_redo());

        for i in 0..(HL_HISTORY_CAP + 10) {
            history.record(&vec![hl(&format!("h{i}"))]);
        }
        assert!(history.undo.len() <= HL_HISTORY_CAP);
    }

    #[::core::prelude::v1::test]
    fn highlight_alpha_is_visible_in_light_and_dark() {
        let light = highlight_hsla("yellow", false);
        let dark = highlight_hsla("blue", true);
        assert!(light.a >= 0.40);
        assert!(dark.a >= 0.35);
    }

    #[::core::prelude::v1::test]
    fn toc_extracts_h1_h2_h3_with_block_indices_and_plain_titles() {
        let md = "# 第一章\n\n正文。\n\n## 1.1 小节\n\n更多正文。\n\n### 1.1.1 三级小节\n\n```\n# 代码里的井号\n```\n\n## 第二章 `代码` 与 [链接](https://example.com)\n";
        let toc = extract_toc(md);
        assert_eq!(toc.len(), 4, "一至三级标题全部收录");
        assert_eq!(toc[0].level, 1);
        assert_eq!(toc[0].title, "第一章");
        assert_eq!(toc[0].block_ix, 0);
        assert_eq!(toc[1].level, 2);
        assert_eq!(toc[1].title, "1.1 小节");
        // 块下标 = 顶层节点序号：标题、段落、标题、段落、标题(三级)、代码块、标题(二级)
        assert_eq!(toc[1].block_ix, 2);
        assert_eq!(toc[2].level, 3);
        assert_eq!(toc[2].title, "1.1.1 三级小节");
        assert_eq!(toc[2].block_ix, 4);
        assert_eq!(toc[3].title, "第二章 代码 与 链接");
        assert_eq!(toc[3].block_ix, 6);
        assert_eq!(toc[3].level, 2);
    }

    #[::core::prelude::v1::test]
    fn toc_tick_layout_never_exceeds_the_rail_budget() {
        // 少量标题：按 10px 上限排布。
        let (slot, rail) = toc_tick_layout(10, 460.0);
        assert_eq!(slot, 10.0);
        assert!((rail - 100.0).abs() < 0.01);
        // 中等数量：压缩到刚好铺满预算。
        let (slot, rail) = toc_tick_layout(100, 460.0);
        assert!((slot - 4.6).abs() < 0.01, "{slot}");
        assert!((rail - 460.0).abs() < 0.01, "{rail}");
        // 超多标题：间距继续收缩，绝不再因 4px 下限溢出阅读区。
        for count in [1, 50, 115, 116, 200, 500, 2000] {
            let (_, rail) = toc_tick_layout(count, 460.0);
            assert!(rail <= 460.0 + 0.01, "count={count} rail={rail}");
        }
        // 空目录按 1 条计算，不除零（实际渲染在空目录时直接不展示刻度条）。
        let (slot, rail) = toc_tick_layout(0, 300.0);
        assert_eq!(slot, 10.0);
        assert!((rail - 10.0).abs() < 0.01);
    }

    #[::core::prelude::v1::test]
    fn reader_column_pads_preserve_centered_text_geometry() {
        // 标题区与正文共用这对内边距（同一 reader_column_pads 调用）；
        // 下面按「内容盒宽度 + 左缘」两个不变量断言其与旧居中 max_w 列逐点一致。
        // 面板宽于正文列：内边距吃掉两侧居中槽位后，排版宽度仍等于原先居中列。
        // 覆盖紧凑档（side_pad=220）与居中槽位叠加的组合，防止两段逻辑脱钩。
        for (pane, max_w, side_pad) in [
            (1400.0, 740.0, 28.0),
            (900.0, 620.0, 28.0),
            (1200.0, 880.0, 28.0),
            (781.0, 740.0, 28.0),
            (760.0, 740.0, 220.0),
        ] {
            let (l, r) = reader_column_pads(pane, max_w, side_pad);
            let text_w = pane - l - r;
            assert!(
                (text_w - (max_w - side_pad - 28.0)).abs() < 0.01,
                "pane={pane} max_w={max_w} side_pad={side_pad} text_w={text_w}"
            );
            // 文字块与居中列位置一致：左内边距 = 居中偏移 + side_pad。
            assert!((l - ((pane - max_w) * 0.5 + side_pad)).abs() < 0.01);
            // 两侧槽位等宽：标题与正文共用这对内边距后仍与原居中列对称。
            assert!(((l - side_pad) - (r - 28.0)).abs() < 0.01);
        }
        // 面板窄于正文列：不加槽位，回到原左右内边距，排版宽度随面板收缩。
        let (l, r) = reader_column_pads(600.0, 740.0, 220.0);
        assert_eq!((l, r), (220.0, 28.0));
        assert!(((600.0 - l - r) - (600.0 - 220.0 - 28.0)).abs() < 0.01);
        // 面板恰好等于正文列宽：不产生负槽位。
        let (l, r) = reader_column_pads(740.0, 740.0, 28.0);
        assert_eq!((l, r), (28.0, 28.0));
    }

    #[::core::prelude::v1::test]
    fn reader_side_pad_yields_toc_slot_below_readable_floor() {
        // 标准留槽能把正文保在下限以上：维持目录槽。
        assert_eq!(reader_side_pad(700.0, 740.0), COMPACT_SIDE_PAD);
        // 留槽会让正文跌破下限：收回目录槽，优先保住正文。
        assert_eq!(reader_side_pad(500.0, 740.0), REGULAR_SIDE_PAD);
        // 非紧凑档本来就只有常规边距。
        assert_eq!(reader_side_pad(900.0, 740.0), REGULAR_SIDE_PAD);
        // 收回槽后，正文回到下限以上（500 - 28 - 28 = 444）。
        let (l, r) = reader_column_pads(500.0, 740.0, reader_side_pad(500.0, 740.0));
        assert!((500.0 - l - r) >= MIN_READING_COL_W);
    }

    #[::core::prelude::v1::test]
    fn anno_drawer_side_by_side_keeps_readable_column() {
        // 并排成立的门槛：正文（按标准目录槽）恰为下限 370。
        assert!((anno_text_width(894.0, 740.0) - MIN_READING_COL_W).abs() < 0.01);
        for pane in [894.0, 950.0, 1056.0, 1100.0, 1400.0, 1800.0] {
            let mode = anno_drawer_mode(pane, 740.0, None);
            assert_eq!(mode, AnnoDrawerMode::SideBySide, "pane={pane}");
            assert!(
                anno_text_width(pane, 740.0) + 0.01 >= MIN_READING_COL_W,
                "pane={pane} text={}",
                anno_text_width(pane, 740.0)
            );
        }
    }

    #[::core::prelude::v1::test]
    fn anno_drawer_overlays_when_column_would_break_floor() {
        for pane in [360.0, 400.0, 480.0, 700.0, 850.0, 893.0] {
            assert_eq!(
                anno_drawer_mode(pane, 740.0, None),
                AnnoDrawerMode::Overlay,
                "pane={pane}"
            );
        }
        // 版宽设置 norrow 档不影响门槛：下限取常规档的一半。
        assert_eq!(
            anno_drawer_mode(893.0, 620.0, None),
            AnnoDrawerMode::Overlay
        );
        assert_eq!(
            anno_drawer_mode(894.0, 880.0, None),
            AnnoDrawerMode::SideBySide
        );
    }

    #[::core::prelude::v1::test]
    fn anno_drawer_mode_hysteresis_band() {
        use AnnoDrawerMode::{Overlay, SideBySide};
        // 已并排：正文跌到下限以下才转浮层。
        assert_eq!(anno_drawer_mode(894.0, 740.0, Some(SideBySide)), SideBySide);
        assert_eq!(anno_drawer_mode(893.0, 740.0, Some(SideBySide)), Overlay);
        // 已浮层：正文宽过「下限 + 滞回带」（926）才回并排。
        assert_eq!(anno_drawer_mode(920.0, 740.0, Some(Overlay)), Overlay);
        assert_eq!(anno_drawer_mode(925.0, 740.0, Some(Overlay)), Overlay);
        assert_eq!(anno_drawer_mode(926.0, 740.0, Some(Overlay)), SideBySide);
    }

    #[::core::prelude::v1::test]
    fn anno_drawer_never_compresses_column_below_floor() {
        // 全宽度扫描：并排必保正文 ≥ 下限；浮层时正文几何与抽屉关闭完全一致。
        let mut pane = 360.0;
        while pane <= 1600.0 {
            let mode = anno_drawer_mode(pane, 740.0, None);
            let (l, r) = reader_column_pads(pane, 740.0, reader_side_pad(pane, 740.0));
            let closed_text = (pane - l - r).max(0.0);
            if mode == AnnoDrawerMode::SideBySide {
                assert!(
                    anno_text_width(pane, 740.0) + 0.01 >= MIN_READING_COL_W,
                    "pane={pane} 并排跌破下限"
                );
            } else if pane >= 426.0 {
                // 浮层时正文保持关闭抽屉的满宽；426 以下是窗口物理下限，无法再保。
                assert!(
                    closed_text + 0.01 >= MIN_READING_COL_W,
                    "pane={pane} 浮层正文 {closed_text} 跌破下限"
                );
            }
            pane += 2.0;
        }
    }

    #[::core::prelude::v1::test]
    fn toc_entries_match_all_body_headings_in_document_order() {
        let md = "# 一\n\n正文\n\n## 二\n\n正文\n\n### 三\n\n正文\n\n#### 四级不收录\n\n正文\n\n## 四\n";
        let toc = extract_toc(md);
        let heading_lines: Vec<&str> = md
            .lines()
            .map(str::trim)
            .filter(|line| {
                let hashes = line.chars().take_while(|c| *c == '#').count();
                (1..=3).contains(&hashes) && line[hashes..].starts_with(' ')
            })
            .collect();
        assert_eq!(
            toc.len(),
            heading_lines.len(),
            "目录条目数必须等于正文一至三级标题数"
        );
        let toc_titles: Vec<&str> = toc.iter().map(|e| e.title.as_str()).collect();
        let body_titles: Vec<&str> = heading_lines
            .iter()
            .map(|line| line.trim_start_matches('#').trim())
            .collect();
        assert_eq!(toc_titles, body_titles, "标题文字必须逐字取自正文");
        assert_eq!(
            toc.iter().map(|e| e.level).collect::<Vec<_>>(),
            vec![1, 2, 3, 2]
        );
    }

    #[::core::prelude::v1::test]
    fn toc_empty_or_headingless_markdown_yields_nothing() {
        assert!(extract_toc("").is_empty());
        assert!(extract_toc("只有正文，没有标题。\n\n#### 四级不收录\n").is_empty());
        assert_eq!(extract_toc("### 三级标题会被收录\n").len(), 1);
        // 代码块里的 # 不会被当成标题。
        assert!(extract_toc("```\n# not a heading\n```\n").is_empty());
    }

    #[::core::prelude::v1::test]
    fn toc_scroll_boundary_picks_last_heading_at_or_before_top() {
        let toc = extract_toc("# A\n\n正文\n\n## B\n\n正文\n\n## C\n\n正文\n");
        assert_eq!(toc.len(), 3);
        // 与滚动回调相同的规则：块下标 <= 视口首块的最后一个标题。
        let current = |first_block: usize| {
            toc.iter()
                .rposition(|entry| entry.block_ix <= first_block)
        };
        assert_eq!(current(0), Some(0));
        assert_eq!(current(toc[1].block_ix), Some(1));
        assert_eq!(current(toc[2].block_ix + 1), Some(2));
    }

    // ---------- 阅读批：字体预设 / 首行缩进 / 图片居中 / 归档确认 ----------

    #[::core::prelude::v1::test]
    fn font_preset_resolves_installed_family_and_falls_back_silently() {
        let available: Vec<String> = ["Segoe UI", "SimSun", "KaiTi", "YouYuan"]
            .into_iter()
            .map(str::to_string)
            .collect();
        // 平台候选按优先级命中已安装字族；大小写不同也算命中，返回真实族名。
        assert_eq!(
            resolve_reader_font("serif", &available).as_deref(),
            Some("SimSun")
        );
        assert_eq!(
            resolve_reader_font("kai", &available).as_deref(),
            Some("KaiTi")
        );
        assert_eq!(
            resolve_reader_font("round", &available).as_deref(),
            Some("YouYuan")
        );
        // 系统黑体走应用默认字体，不强行指定字族。
        assert_eq!(resolve_reader_font("system", &available), None);
        // 当前平台没有任何候选字族时静默回退默认（None），选中态由设置保留。
        let none: Vec<String> = Vec::new();
        assert_eq!(resolve_reader_font("serif", &none), None);
        assert_eq!(resolve_reader_font("kai", &none), None);
        // Windows 中文系统 DirectWrite 返回本地化族名：宋体/楷体/幼圆也要命中。
        let localized: Vec<String> = ["Microsoft YaHei UI", "宋体", "楷体", "幼圆"]
            .into_iter()
            .map(str::to_string)
            .collect();
        assert_eq!(
            resolve_reader_font("serif", &localized).as_deref(),
            Some("宋体")
        );
        assert_eq!(
            resolve_reader_font("kai", &localized).as_deref(),
            Some("楷体")
        );
        assert_eq!(
            resolve_reader_font("round", &localized).as_deref(),
            Some("幼圆")
        );
    }

    #[::core::prelude::v1::test]
    fn indent_prefixes_body_paragraphs_only() {
        let md = "# 标题\n\n第一段\n\n- 列表项\n\n![图](files/a.jpg)\n\n第二段\n";
        let (display, map) = IndentMap::build_display(md, true);
        assert!(!map.is_empty());
        assert!(display.starts_with("# 标题"), "标题不能插缩进：{display}");
        assert!(
            display.contains("\n\n　　第一段\n"),
            "正文段落段首要缩进两字：{display}"
        );
        assert!(
            display.contains("\n\n- 列表项"),
            "列表项不能插缩进：{display}"
        );
        assert!(
            display.contains("![图](files/a.jpg)"),
            "纯图片段落由居中块接管，不能插缩进：{display}"
        );
        assert!(
            display.contains("\n\n　　第二段"),
            "图片之后的正文段落照常缩进：{display}"
        );
    }

    #[::core::prelude::v1::test]
    fn indent_map_round_trips_offsets_and_clamps_prefix_selection() {
        let md = "第一段\n\n第二段\n";
        let (display, map) = IndentMap::build_display(md, true);
        assert!(display.starts_with("　　第一段"));
        let src = md.find("第二段").unwrap();
        let disp = display.find("第二段").unwrap();
        // 正文偏移 ↔ 展示偏移来回映射不漂移。
        assert_eq!(
            map.to_display(src..src + "第二段".len()),
            disp..disp + "第二段".len()
        );
        assert_eq!(
            map.to_source(disp..disp + "第二段".len()),
            src..src + "第二段".len()
        );
        // 拖选起点落在缩进空格内部时夹回段首，不把空白写进区间。
        assert_eq!(map.to_source(2..disp + "第二段".len()).start, 0);
        // 关闭缩进：原样返回，映射表为空（旧行为）。
        let (plain, identity) = IndentMap::build_display(md, false);
        assert_eq!(plain, md);
        assert!(identity.is_empty());
        assert_eq!(identity.to_source(3..7), 3..7);
        assert_eq!(identity.to_display(3..7), 3..7);
    }

    #[::core::prelude::v1::test]
    fn image_only_paragraphs_are_claimed_for_centering() {
        use gpui_kit::component::text::markdown_ast::Node;
        let mut options = markdown::ParseOptions::gfm();
        options.constructs.math_text = true;
        options.constructs.math_flow = true;
        let doc = markdown::to_mdast(
            "![a](files/a.jpg \"图注\")\n\n段落文字 ![b](files/b.jpg)\n\n[![c](files/c.png)](https://example.com/c)",
            &options,
        )
        .expect("parse markdown");
        let Node::Root(root) = &doc else {
            panic!("expected root");
        };
        let sizes: HashMap<String, (f32, f32)> =
            HashMap::from([("files/a.jpg".to_string(), (700.0, 350.0))]);
        // 纯图片段落（带 markdown 标题=图注）被接管，版位来自尺寸记录。
        let first = centered_image_data(&sizes, &root.children[0]).expect("纯图片段落应居中");
        assert_eq!(first.dest, "files/a.jpg");
        assert_eq!((first.width, first.height), (Some(700.0), Some(350.0)));
        assert_eq!(first.title.as_deref(), Some("图注"));
        // 图文混排段落保持 TextView 原生内联排版，不被接管。
        assert!(centered_image_data(&sizes, &root.children[1]).is_none());
        // 链接包裹的纯图片段落也居中，链接保留用于点击。
        let linked = centered_image_data(&sizes, &root.children[2]).expect("链接图片段落应居中");
        assert_eq!(linked.dest, "files/c.png");
        assert_eq!(linked.link.as_deref(), Some("https://example.com/c"));
    }

    #[::core::prelude::v1::test]
    fn image_caption_falls_back_to_alt_and_carriers_stay_inline() {
        use gpui_kit::component::text::markdown_ast::Node;
        let mut options = markdown::ParseOptions::gfm();
        options.constructs.math_text = true;
        options.constructs.math_flow = true;
        let doc = markdown::to_mdast(
            "![截图说明](files/alt.jpg)\n\n![x](files/t.jpg \"真图注\")",
            &options,
        )
        .expect("parse markdown");
        let Node::Root(root) = &doc else {
            panic!("expected root");
        };
        let sizes = HashMap::new();
        // title 缺失时图注回退 alt；title 存在时 title 优先。
        let alt_only = centered_image_data(&sizes, &root.children[0]).expect("纯图片段落应接管");
        assert_eq!(alt_only.title.as_deref(), Some("截图说明"));
        let titled = centered_image_data(&sizes, &root.children[1]).expect("纯图片段落应接管");
        assert_eq!(titled.title.as_deref(), Some("真图注"));
        // sup/sub/kbd/small 的载体图片不是正文图片，居中块必须让给行内插件。
        let carrier_md = format!("![{}sup:32](#)", '\u{E000}');
        let carrier_doc = markdown::to_mdast(&carrier_md, &options).expect("parse");
        let Node::Root(carrier_root) = &carrier_doc else {
            panic!("expected root");
        };
        assert!(
            centered_image_data(&sizes, &carrier_root.children[0]).is_none(),
            "载体图片不能被居中块接管"
        );
    }

    #[::core::prelude::v1::test]
    fn inline_tag_rewrites_compose_with_indent_offsets() {
        let md = "第一段 m<sup>2</sup> 结束\n\n第二段\n";
        let (display, map) = IndentMap::build_display(md, true);
        assert!(display.contains("](#)"), "标签应改写为载体：{display}");
        assert!(!display.contains("<sup>"), "{display}");
        assert!(display.starts_with("　　第一段 m"), "{display}");
        // 改写 + 缩进之后，正文偏移 ↔ 展示偏移仍然对得上。
        let src = md.find("第二段").unwrap();
        let disp = display.find("第二段").unwrap();
        assert_eq!(map.to_display(src..src + 9), disp..disp + 9);
        assert_eq!(map.to_source(disp..disp + 9), src..src + 9);
        // 覆盖 <sup>…</sup> 的高亮整段映射到载体图片。
        let sup_start = md.find("<sup>").unwrap();
        let sup_end = md.find("</sup>").unwrap() + "</sup>".len();
        let mapped = map.to_display(sup_start..sup_end);
        let carrier_start = display.find("![").unwrap();
        let carrier_end = carrier_start + display[carrier_start..].find("](#)").unwrap() + 4;
        assert_eq!(mapped, carrier_start..carrier_end);
        assert_eq!(map.to_source(mapped), sup_start..sup_end);
    }

    #[::core::prelude::v1::test]
    fn copy_strips_rendered_indent_but_keeps_user_spaces() {
        // 复制时行首成对全角空格被还原；段落中间与单个全角空格原样保留。
        assert_eq!(
            strip_render_indent("　　第一段\n\n　　第二段中间　空格"),
            "第一段\n\n第二段中间　空格"
        );
        assert_eq!(strip_render_indent("没有缩进的段落"), "没有缩进的段落");
        // 单个行首全角空格不属于缩进前缀，不动它。
        assert_eq!(strip_render_indent("　单空格"), "　单空格");
    }

    #[::core::prelude::v1::test]
    fn reader_state_defaults_keep_indent_off_and_archive_unconfirmed() {
        let state = ClipReaderState::loading("cap_defaults".to_string());
        assert!(!state.archive_confirm_open, "归档确认气泡默认关闭");
        assert!(state.indent_map.is_empty(), "首行缩进默认关闭（空映射表）");
        assert_eq!(state.display_markdown, None);
        assert_eq!(state.pending_find, None);
    }

    #[::core::prelude::v1::test]
    fn find_text_range_prefers_whole_query_then_tokens() {
        // 整串出现时用整串。
        assert_eq!(
            find_text_range("前文 设计系统 后文", "设计系统"),
            Some("前文 ".len().."前文 ".len() + "设计系统".len())
        );
        // 整串不在时退回逐词；ASCII 大小写不敏感。
        let hay = "Sunset over the sea";
        let range = find_text_range(hay, "missing sunset").unwrap();
        assert_eq!(&hay[range], "Sunset");
        // 中文多词、跨空格输入。
        let hay = "海边 日落 与潮汐";
        let range = find_text_range(hay, "不存在 潮汐").unwrap();
        assert_eq!(&hay[range], "潮汐");
        // 找不到或空查询。
        assert_eq!(find_text_range("正文", "ไม่มี"), None);
        assert_eq!(find_text_range("正文", "   "), None);
    }
}
