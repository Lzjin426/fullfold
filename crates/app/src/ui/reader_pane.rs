//! 网页剪藏模式第三栏：常驻沉浸阅读器 + 划词高亮与批注 + 底部快捷归类栏 + 网页单图预览。

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::{RangeHighlight, TextView, TextViewState, TextViewStyle};
use gpui_kit::component::{h_flex, v_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::api::{Highlight, InsertKind, Item, ItemId, ItemKind, ItemStatus, Patch};
use crate::bg::Job;
use crate::palette::{alpha_mul, folder_color, transparent};
use crate::site_name;
use crate::ui::insert_modal::InsertSide;
use crate::{ContextMenu, ContextMenuKind};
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
    /// 当前呈现方式：纯净阅读 / 网页快照（无快照或非文章时固定 Clean）。
    pub view_mode: ReaderViewMode,
    pub annotations_open: bool,
    pub bottom_folder_open: bool,
    pub tag_input: Option<(Entity<InputState>, Subscription)>,
    pub editing_hl: Option<(String, Entity<InputState>, Subscription)>,
    /// 当前文章的划词高亮 / 批注撤销栈（快照整组 highlights）。
    pub hl_history: HighlightHistory,
    /// 正文本地动图 URI -> 静态首帧缓存路径（避免 GPUI 全帧解码）。
    pub image_overrides: HashMap<String, PathBuf>,
    /// 正文插入 / 删除插入已发往后台、结果未回。期间禁止改高亮与再次编辑正文：
    /// 高亮 Patch 会整表覆盖，用的还是未平移的旧偏移。
    pub body_edit_pending: bool,
    /// 插入 / 删除后等待在首帧渲染后补发一次的定位；用户手动滚动即作废。
    pub pending_body_reveal: Option<PendingBodyReveal>,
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
            view_mode: ReaderViewMode::Clean,
            annotations_open: false,
            bottom_folder_open: false,
            tag_input: None,
            editing_hl: None,
            hl_history: HighlightHistory::default(),
            image_overrides: HashMap::new(),
            body_edit_pending: false,
            pending_body_reveal: None,
        }
    }
}

/// 正文编辑进行中时，拦下高亮与正文改动的提示语。
pub(crate) const BODY_EDIT_PENDING_NOTICE: &str = "正文正在更新，请稍候再操作";

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 阅读顶栏右侧实际渲染的按钮（从左到右）；tooltip 槽位据此动态倒序计算。
fn visible_reader_tools(has_origin: bool, is_article: bool) -> Vec<&'static str> {
    let mut tools = Vec::with_capacity(6);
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

/// 正文里附加进文章的本地视频链接（`files/video/…`）→ 条目目录下的绝对路径。
///
/// 不是本地视频链接时返回 `None`；是本地视频链接但没有条目目录或路径可疑时返回
/// `Some(None)`，调用方既不打开文件也不当成网页链接。
fn local_video_path(href: &str, item_dir: Option<&std::path::Path>) -> Option<Option<PathBuf>> {
    let raw = href.trim();
    let rel = raw.strip_prefix("./").unwrap_or(raw);
    if !rel.starts_with("files/video/") {
        return None;
    }
    let has_traversal =
        rel.contains('\\') || rel.split('/').any(|seg| seg == ".." || seg.is_empty());
    if has_traversal {
        return Some(None);
    }
    Some(item_dir.map(|dir| dir.join(rel)))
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

// ---------- 正文顶层块 ↔ content.md 字节范围（右键插入、插入/删除后定位） ----------

/// 右键处找不到对应段落时的提示语。
pub(crate) const BLOCK_LOCATE_FAILED_NOTICE: &str = "无法定位该段落，请划词后插入";

/// 正文段后间距（rem），与正文 `TextViewStyle::paragraph_gap` 一致；右键按行定位时从块高里扣掉。
const BODY_PARAGRAPH_GAP_REMS: f32 = 0.95;

/// 插入 / 删除后补发定位的最长等待：超长文章后台解析慢时，等到正文出来再滚，超时就放弃。
const BODY_REVEAL_WAIT: Duration = Duration::from_secs(5);

/// 正文已解析好、只差列表渲染出来时最多再等的帧数：正常下一帧就有列表项，
/// 一直没有（正文没有任何块、正文视图没被渲染）就放弃，不空转到超时。
const BODY_REVEAL_LIST_WAIT_FRAMES: u8 = 10;

/// 与 `TextView` 内部一致的 Markdown 解析选项。
///
/// 对齐 gpui-base 0.12 `MarkdownExtensions::parse_options`：GFM + 行内 / 块级数学，
/// 未开启 frontmatter、MDX，也未关闭原始 HTML（阅读器没有注册任何 Markdown 扩展）。
fn text_view_parse_options() -> ::markdown::ParseOptions {
    let mut options = ::markdown::ParseOptions::gfm();
    options.constructs.frontmatter = false;
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    options
}

/// content.md 每个顶层块的字节范围，顺序与 `TextView` 虚拟列表的项一一对应。
///
/// `TextView` 把 mdast 根节点的每个子节点（含定义、HTML 等）各渲染成列表的一项，
/// 未认领的数学只在段落内部展开，不改变顶层块数；解析器 panic 时它退回成整篇一个段落，
/// 这里同样返回一个覆盖全文的块。解析报错（`TextView` 显示错误而非正文）返回 `None`。
pub(crate) fn top_level_block_ranges(markdown: &str) -> Option<Vec<Range<usize>>> {
    let blocks = top_level_blocks(markdown)?;
    Some(blocks.into_iter().map(|block| block.range).collect())
}

/// 正文的一个顶层块：源码字节范围 + 是否普通文字段落。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TopLevelBlock {
    pub range: Range<usize>,
    /// 普通文字段落：渲染成等高的正文行，右键胶囊可按行定位。
    /// 标题、代码块、表格、列表、引用，以及含图片的段落、视频链接行都不算。
    pub is_paragraph: bool,
}

/// 同 [`top_level_block_ranges`]，顺带给出每块是否普通文字段落。
fn top_level_blocks(markdown: &str) -> Option<Vec<TopLevelBlock>> {
    let options = text_view_parse_options();
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        ::markdown::to_mdast(markdown, &options)
    }));
    let root = match parsed {
        Ok(Ok(root)) => root,
        Ok(Err(_)) => return None,
        // 解析器 panic 时 `TextView` 把全文当一个段落渲染。
        Err(_) => {
            return Some(vec![TopLevelBlock {
                range: 0..markdown.len(),
                is_paragraph: true,
            }])
        }
    };
    let children = root.children()?;
    children
        .iter()
        .map(|node| {
            let pos = node.position()?;
            Some(TopLevelBlock {
                range: pos.start.offset..pos.end.offset,
                is_paragraph: is_plain_text_paragraph(node),
            })
        })
        .collect()
}

/// 顶层节点是否普通文字段落：mdast 段落，且不含图片、也不是单独一行的本地视频链接。
fn is_plain_text_paragraph(node: &::markdown::mdast::Node) -> bool {
    use ::markdown::mdast::Node;
    let Node::Paragraph(paragraph) = node else {
        return false;
    };
    let has_image = paragraph
        .children
        .iter()
        .any(|child| matches!(child, Node::Image(_) | Node::ImageReference(_)));
    let is_video_link_line = match paragraph.children.as_slice() {
        [Node::Link(link)] => local_video_path(&link.url, None).is_some(),
        _ => false,
    };
    !has_image && !is_video_link_line
}

/// 虚拟列表第 `item_ix` 项对应的顶层块（源码字节范围 + 是否普通段落）。
///
/// 解析出的顶层块数与列表项数 `item_count` 不一致时说明映射对不上，返回 `None`（无法定位）。
pub(crate) fn block_for_item(
    markdown: &str,
    item_ix: usize,
    item_count: usize,
) -> Option<TopLevelBlock> {
    let blocks = top_level_blocks(markdown)?;
    if blocks.len() != item_count {
        return None;
    }
    blocks.get(item_ix).cloned()
}

// ---------- 正文右键「插入」胶囊的定位 ----------

/// 浮动胶囊（划词胶囊、右键插入胶囊）顶边的最小值：再往上就会压住顶栏，改翻到光标下方。
const POPOVER_MIN_TOP: f32 = 54.0;

/// 右键插入胶囊的估算尺寸（高度即操作胶囊外壳高度；宽度按「图标 + 插入」按钮估算）。
pub(crate) const BLOCK_INSERT_PILL_W: f32 = 72.0;
pub(crate) const BLOCK_INSERT_PILL_H: f32 = ACTION_PILL_H;

/// 胶囊底边与段落行顶的间距。
const PILL_GAP_ABOVE_LINE: f32 = 6.0;
/// 胶囊底边与光标的间距（划词胶囊、右键胶囊退回默认时共用）。
const PILL_GAP_ABOVE_CURSOR: f32 = 10.0;
/// 翻到下方时胶囊顶边与光标的间距（划词胶囊、右键胶囊共用）。
const PILL_GAP_BELOW_CURSOR: f32 = 24.0;
/// 从块高反推出的行高与传入行高之差的容差（px）。
///
/// 调用方传入的行高已吸附到设备像素，剩下的主要是段后间距等取整误差；
/// 反推的行高把这些误差摊到每行，落在容差内即可信。
const LINE_HEIGHT_TOLERANCE: f32 = 0.75;

/// 段落块的文字高度：块高扣掉段后间距；最后一块没有段后间距，不扣。
pub(crate) fn paragraph_text_height(item_h: f32, is_last: bool, gap_px: f32) -> f32 {
    if is_last {
        return item_h;
    }
    item_h - gap_px
}

/// 正文段落里光标所在行的行顶（窗口坐标）。
///
/// `text_top` / `text_h` 为段落文字区域（不含段后间距），`nominal_line_h` 为设置里的名义行高
/// （调用方应先吸附到设备像素）。
/// 实际行高不直接用名义值：渲染时会吸附到设备像素，误差逐行累积，长段落会算错行。
/// 这里按 `round(text_h / nominal_line_h)` 估行数、再用 `text_h / 行数` 反推实际行高，
/// 误差不随行数累积。反推的行高与名义值差得多（混排了行内图片、公式等撑高的行）时
/// 按行推算不可信，返回 `None`。
///
/// 这是 TextView 未公开行布局时的推断；上游提供按坐标取行的接口后可整块换掉。
pub(crate) fn paragraph_line_top(
    text_top: f32,
    text_h: f32,
    cursor_y: f32,
    nominal_line_h: f32,
) -> Option<f32> {
    if nominal_line_h <= 0.0 {
        return None;
    }
    let rows = (text_h / nominal_line_h).round();
    if rows < 1.0 {
        return None;
    }
    let line_h = text_h / rows;
    let off_grid = (line_h - nominal_line_h).abs() > LINE_HEIGHT_TOLERANCE;
    if off_grid {
        return None;
    }
    // 光标落在段后间距里时归到最后一行。
    let row = ((cursor_y - text_top) / line_h).floor().clamp(0.0, rows - 1.0);
    Some(text_top + row * line_h)
}

/// 浮动胶囊的左边：以 `anchor_x` 居中，左右夹在阅读区（`reader_left` 至窗口右缘）内。
pub(crate) fn popover_left(anchor_x: f32, pop_w: f32, reader_left: f32, viewport_w: f32) -> f32 {
    let min_x = (reader_left + 12.0).min((viewport_w - pop_w - 12.0).max(12.0));
    let max_x = (viewport_w - pop_w - 12.0).max(min_x);
    (anchor_x - pop_w * 0.5).clamp(min_x, max_x)
}

/// 浮动胶囊的顶边：优先让底边落在 `above_bottom`；上方空间不足时翻到下方，顶边取 `below_top`。
pub(crate) fn popover_top(above_bottom: f32, below_top: f32, pop_h: f32, viewport_h: f32) -> f32 {
    let top = above_bottom - pop_h;
    if top >= POPOVER_MIN_TOP {
        return top;
    }
    below_top.min((viewport_h - pop_h - 56.0).max(64.0))
}

/// 右键插入胶囊的左上角（窗口坐标）。
///
/// `line_top` 为普通段落里光标所在行的行顶（见 [`paragraph_line_top`]），有则胶囊底边贴在行顶
/// 上方 6px；没有（非段落块、行推算不可信）则贴在光标上方 10px。上方放不下时翻到光标下方。
pub(crate) fn block_insert_pill_origin(
    cursor: (f32, f32),
    line_top: Option<f32>,
    reader_left: f32,
    viewport: (f32, f32),
) -> (f32, f32) {
    let (cursor_x, cursor_y) = cursor;
    let (viewport_w, viewport_h) = viewport;
    let left = popover_left(cursor_x, BLOCK_INSERT_PILL_W, reader_left, viewport_w);
    let above_bottom = match line_top {
        Some(line_top) => line_top - PILL_GAP_ABOVE_LINE,
        None => cursor_y - PILL_GAP_ABOVE_CURSOR,
    };
    let below_top = cursor_y + PILL_GAP_BELOW_CURSOR;
    let top = popover_top(above_bottom, below_top, BLOCK_INSERT_PILL_H, viewport_h);
    (left, top)
}

/// 右键点 `y`（窗口坐标）落在哪个已布局的列表项里。
///
/// 从首个可见项 `first_ix` 往后找，`bounds_for` 给出各项的窗口区域（未布局返回 `None`）；
/// 点在首项之上或所有已布局项之下时返回 `None`。
pub(crate) fn item_ix_at_y(
    y: Pixels,
    first_ix: usize,
    item_count: usize,
    bounds_for: impl Fn(usize) -> Option<Bounds<Pixels>>,
) -> Option<usize> {
    for ix in first_ix..item_count {
        let bounds = bounds_for(ix)?;
        if y < bounds.top() {
            return None;
        }
        if y < bounds.bottom() {
            return Some(ix);
        }
    }
    None
}

/// 插入完成后要定位的源码范围：新正文里插入块本身。
///
/// `offset` 为插入记录的块起点；对不上（理论上不会）时退而找离它最近的同文块。
pub(crate) fn inserted_block_reveal_range(
    markdown: &str,
    offset: usize,
    block: &str,
) -> Option<Range<usize>> {
    if block.is_empty() {
        return None;
    }
    let exact = offset..offset + block.len();
    if markdown.get(exact.clone()) == Some(block) {
        return Some(exact);
    }
    markdown
        .match_indices(block)
        .map(|(start, _)| start)
        .min_by_key(|start| start.abs_diff(offset))
        .map(|start| start..start + block.len())
}

/// 删除完成后要定位的源码范围：被删位置之后的第一个块；删的已是文末则取最后一块。
///
/// `removed_offset` 为被删插入记录的块起点（删除前正文里的偏移，删除点之前的内容不变）。
pub(crate) fn removal_reveal_range(markdown: &str, removed_offset: usize) -> Option<Range<usize>> {
    let blocks = top_level_block_ranges(markdown)?;
    let after = blocks.iter().find(|block| block.end > removed_offset);
    after.or(blocks.last()).cloned()
}

/// 目标范围映射不到渲染文字时的退路：其后的块由近到远，再其前的块由近到远。
///
/// 独立图片、视频链接行等可能没有可映射的渲染文字，`range_for_source` 返回 `None`，
/// 这时退而定位相邻的文字块。
pub(crate) fn reveal_fallback_blocks(markdown: &str, target: &Range<usize>) -> Vec<Range<usize>> {
    const NEIGHBORS: usize = 3;
    let Some(blocks) = top_level_block_ranges(markdown) else {
        return Vec::new();
    };
    let following = blocks
        .iter()
        .filter(|block| block.start >= target.end)
        .take(NEIGHBORS);
    let preceding = blocks
        .iter()
        .rev()
        .filter(|block| block.end <= target.start)
        .take(NEIGHBORS);
    following.chain(preceding).cloned().collect()
}

/// 各顶层块在原文里对应的源码切片（测试用）。
#[cfg(test)]
pub(crate) fn block_slices(md: &str) -> Vec<&str> {
    top_level_block_ranges(md)
        .expect("解析成功")
        .into_iter()
        .map(|range| &md[range])
        .collect()
}

/// 插入 / 删除后等待补发的一次定位。
#[derive(Clone, Debug)]
pub(crate) struct PendingBodyReveal {
    pub source: Range<usize>,
    pub requested_at: Instant,
    /// 正文已解析好后，为等列表渲染已经多请求的帧数。
    pub list_wait_frames: u8,
}

impl AppView {
    /// 当前阅读的文章是否有正文插入 / 删除插入还在后台进行。
    pub(crate) fn clip_body_edit_pending(&self) -> bool {
        self.clip_reader
            .as_ref()
            .is_some_and(|c| c.body_edit_pending)
    }

    /// 正文编辑进行中时弹出提示并返回 true，调用方据此直接放弃本次操作。
    pub(crate) fn reject_while_body_edit_pending(&mut self) -> bool {
        if !self.clip_body_edit_pending() {
            return false;
        }
        self.show_notice(BODY_EDIT_PENDING_NOTICE.into());
        true
    }

    pub fn open_clip_in_pane(&mut self, id: ItemId) {
        if let Some(cur) = &self.clip_reader {
            if cur.id == id {
                return;
            }
        }
        // 切文章会条件卸载顶栏按钮，复位悬停意图，避免旧气泡残留。
        self.hover_intent.reset();
        let prev_anno = self
            .clip_reader
            .as_ref()
            .map(|c| c.annotations_open)
            .unwrap_or(false);
        // 切文章前把上一篇文章的正文首帧 / 大图纹理交还给有界缓存释放。
        self.queue_reader_image_releases();
        let mut next = ClipReaderState::loading(id.clone());
        next.annotations_open = prev_anno;
        self.clip_reader = Some(next);
        self.bg.send(Job::ArticleFull(id.clone()));
        let _ = self.original_for_preview(&id);
    }

    pub fn apply_article_full(
        &mut self,
        id: ItemId,
        item_res: std::result::Result<Item, String>,
        dir: Option<PathBuf>,
        markdown: Option<std::result::Result<String, String>>,
        snapshot: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let mut frames_job: Option<(ItemId, String, PathBuf, PathBuf)> = None;
        let mut rebuild_now = false;
        {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            if clip.id != id {
                return;
            }
            clip.loading = false;
            clip.dir = dir;
            clip.snapshot = snapshot;
            // 无快照或非文章时，「网页快照」不可用：自动落回纯净阅读。
            if clip.snapshot.is_none() {
                clip.view_mode = ReaderViewMode::Clean;
            }
            match item_res {
                Ok(item) => {
                    let is_article = item.kind == ItemKind::Article;
                    let unread = !item.read;
                    clip.item = Some(item);
                    if is_article {
                        match markdown {
                            Some(Ok(md)) => {
                                clip.markdown = Some(md.clone());
                                clip.error = None;
                                clip.image_overrides.clear();
                                // 首帧解码涉及磁盘 + 图片解码，放到后台线程；完成前显示载入态。
                                if let (Some(dir), Some(root)) = (
                                    clip.dir.clone(),
                                    self.lib.as_ref().map(|l| l.root.clone()),
                                ) {
                                    clip.loading = true;
                                    frames_job = Some((
                                        id.clone(),
                                        md,
                                        dir,
                                        crate::reader_frames::cache_dir(&root),
                                    ));
                                } else {
                                    rebuild_now = true;
                                }
                            }
                            Some(Err(e)) => {
                                clip.markdown = None;
                                clip.error = Some(e);
                                clip.tv_state = None;
                                clip._tv_sub = None;
                            }
                            None => {}
                        }
                    } else {
                        clip.markdown = None;
                        clip.error = None;
                        clip.tv_state = None;
                        clip._tv_sub = None;
                        clip.view_mode = ReaderViewMode::Clean;
                    }
                    // 打开即自动标记为已读（Cubox 标准体验）
                    if unread {
                        self.set_read_for(vec![id], true, false, cx);
                    }
                }
                Err(e) => {
                    clip.error = Some(e);
                }
            }
        }
        if let Some((id, md, dir, cache)) = frames_job {
            self.start_reader_frames(id, md, dir, cache, cx);
            cx.notify();
        } else if rebuild_now {
            if let Some(clip) = &mut self.clip_reader {
                clip.loading = false;
            }
            self.rebuild_clip_text_view(cx);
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

    /// 后台生成正文动图首帧映射，完成后回到 UI 线程重建 TextView。
    fn start_reader_frames(
        &mut self,
        id: ItemId,
        markdown: String,
        dir: PathBuf,
        cache: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let bg = cx.background_executor().clone();
        let task = cx.spawn(async move |this, cx| {
            let frames = bg
                .spawn(async move { crate::reader_frames::hydrate(&markdown, &dir, &cache) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.clip_reader.as_ref().map(|c| &c.id) != Some(&id) {
                    return;
                }
                if let Some(clip) = &mut app.clip_reader {
                    clip.image_overrides = frames;
                    clip.loading = false;
                }
                app.rebuild_clip_text_view(cx);
            });
        });
        task.detach();
    }

    pub(crate) fn rebuild_clip_text_view(&mut self, cx: &mut Context<Self>) {
        let Some(md) = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.markdown.clone())
        else {
            return;
        };
        // 公式排版字体（KaTeX）与正文 Markdown 扩展：行内 `$…$` / 块级 `$$…$$`。
        crate::math::load_fonts(cx);
        let tv = cx.new(|cx| TextViewState::markdown(&md, cx));
        let sub = cx.observe(&tv, |this, state, cx| {
            let (is_sel, src_range, text) = {
                let s = state.read(cx);
                (s.is_selecting(), s.selected_source_range(), s.selected_text())
            };
            if let Some(clip) = &mut this.clip_reader {
                if is_sel {
                    clip.was_selecting = true;
                    clip.sync_sel_frames = 2;
                } else if let Some(range) = src_range {
                    let fallback = clip
                        .markdown
                        .as_deref()
                        .and_then(|m| m.get(range.clone()))
                        .unwrap_or("");
                    let quote = if !text.trim().is_empty() {
                        text.trim().to_string()
                    } else {
                        fallback.trim().to_string()
                    };
                    if !quote.is_empty() && range.start < range.end {
                        clip.pending_sel = Some(PendingSelection {
                            start: range.start,
                            end: range.end,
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
            cx.notify();
        });
        if let Some(clip) = &mut self.clip_reader {
            clip.tv_state = Some(tv);
            clip._tv_sub = Some(sub);
            clip.pending_sel = None;
        }
        self.sync_clip_highlights(cx);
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
        tv.update(cx, |state, cx| {
            let rendered = state.rendered_text();
            let mut ranges = Vec::new();
            for hl in &highlights {
                let mapped = resolve_highlight_source_range(&md, hl)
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
        if self.reject_while_body_edit_pending() {
            return;
        }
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
                clip.id.clone(),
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
        if self.reject_while_body_edit_pending() {
            return;
        }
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
            if matches!(ev, InputEvent::PressEnter { .. }) {
                let text = ent.read(cx).value().trim().to_string();
                this.commit_highlight_note(&hl_id_sub, text, cx);
            }
        });
        if let Some(clip) = &mut self.clip_reader {
            clip.editing_hl = Some((hl_id, input, sub));
        }
        cx.notify();
    }

    pub fn commit_highlight_note(&mut self, hl_id: &str, note: String, cx: &mut Context<Self>) {
        // 保留输入框与已输入的批注，正文更新完后再按 Enter 保存。
        if self.reject_while_body_edit_pending() {
            return;
        }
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
            (clip.id.clone(), item.highlights.clone())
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
        if self.reject_while_body_edit_pending() {
            return;
        }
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
            (clip.id.clone(), item.highlights.clone())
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
        if self.reject_while_body_edit_pending() {
            return;
        }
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
            (clip.id.clone(), item.highlights.clone())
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
            (clip.id.clone(), item.highlights.clone(), clip.hl_history.can_undo())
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
            (clip.id.clone(), item.highlights.clone())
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
        let tv = tv.clone();
        // 定位到高亮优先：作废还没补发的插入 / 删除定位，免得稍后把滚动位置抢回去。
        if let Some(clip) = &mut self.clip_reader {
            clip.pending_body_reveal = None;
        }
        tv.update(cx, |state, cx| {
            let rendered = state.rendered_text();
            let mapped = src_range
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

    /// 正文右键：找到点中的顶层块，在光标上方弹出只有「插入」按钮的小胶囊。
    ///
    /// 只对已加载正文的文章生效；正文编辑进行中时只提示不弹胶囊；
    /// 块映射对不上（解析出的块数与列表项数不一致、正文尚未按当前内容解析完）时提示改用划词插入。
    /// 普通段落里胶囊贴在光标所在行的上方，其余块贴在光标上方。
    pub fn open_body_context_menu(
        &mut self,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(clip) = &self.clip_reader else {
            return;
        };
        let is_article = clip
            .item
            .as_ref()
            .is_some_and(|item| item.kind == ItemKind::Article);
        let body_loaded = clip.tv_state.is_some() && clip.markdown.is_some();
        if !is_article || !body_loaded {
            return;
        }
        if self.reject_while_body_edit_pending() {
            cx.notify();
            return;
        }
        let Some(clip) = &self.clip_reader else {
            return;
        };
        let (Some(tv), Some(md)) = (clip.tv_state.clone(), clip.markdown.as_deref()) else {
            return;
        };
        let article_id = clip.id.clone();

        let state = tv.read(cx);
        let list = state.list_state();
        let item_count = list.item_count();
        let first_ix = list.logical_scroll_top().item_ix;
        let hit = item_ix_at_y(position.y, first_ix, item_count, |ix| {
            list.bounds_for_item(ix)
        });
        // 没点在任何已布局的块上：静默忽略。
        let Some(item_ix) = hit else {
            return;
        };
        // 点中了但无法映射到源码：提示改用划词插入。
        let parsed_current = state.rendered_text().source() == md;
        let block = parsed_current
            .then(|| block_for_item(md, item_ix, item_count))
            .flatten();
        let Some(block) = block else {
            self.show_notice(BLOCK_LOCATE_FAILED_NOTICE.into());
            cx.notify();
            return;
        };

        // 普通段落按行推算光标所在行的行顶；块高要先扣掉段后间距（最后一块没有）。
        let paragraph_bounds = if block.is_paragraph {
            list.bounds_for_item(item_ix)
        } else {
            None
        };
        let line_top = paragraph_bounds.and_then(|bounds| {
            let is_last_item = item_ix + 1 == item_count;
            let gap_px = BODY_PARAGRAPH_GAP_REMS * window.rem_size().as_f32();
            let text_h = paragraph_text_height(bounds.size.height.as_f32(), is_last_item, gap_px);
            // 名义行高先吸附到设备像素，与渲染一致，长段落估行数才不会差 1。
            let snapped_line_h = window.pixel_snap(px(self.reader_body_line_px())).as_f32();
            paragraph_line_top(
                bounds.top().as_f32(),
                text_h,
                position.y.as_f32(),
                snapped_line_h,
            )
        });
        let (left, top) = block_insert_pill_origin(
            (position.x.as_f32(), position.y.as_f32()),
            line_top,
            self.reader_left(),
            (self.viewport_w, self.viewport_h),
        );

        // 收起划词胶囊与选区，避免两个胶囊叠在一起。
        if let Some(clip) = &mut self.clip_reader {
            clip.pending_sel = None;
            clip.sel_popover_pos = None;
        }
        tv.update(cx, |s, cx| s.clear_selection(cx));
        self.context_menu = Some(ContextMenu {
            kind: ContextMenuKind::ArticleBlock {
                article_id,
                block: (block.range.start, block.range.end),
            },
            pos: point(px(left), px(top)),
        });
        cx.notify();
    }

    /// 右键胶囊「插入」：打开插入弹窗，位置预置为「段落后」（弹窗里仍可切到「段落前」）。
    ///
    /// 块范围当作选区交给弹窗：「之前」提交块起点，「之后」提交块的结束偏移（不含）。
    /// 核心库取「起点 < 偏移」的最后一个块，与传块内最后一个字节等效，又不会在单字节块上落到前一块。
    pub fn insert_at_article_block(
        &mut self,
        article_id: &ItemId,
        block: (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        let still_current = self
            .clip_reader
            .as_ref()
            .is_some_and(|clip| &clip.id == article_id);
        if !still_current {
            cx.notify();
            return;
        }
        self.open_insert_dialog(Some(block), InsertSide::After, window, cx);
    }

    /// 正文字号（px）与行高倍数：渲染正文与右键胶囊按行定位共用这一组取值。
    fn reader_body_font_metrics(&self) -> (f32, f32) {
        let font_size = self.settings.reader_font_size.clamp(13, 22) as f32;
        let line_height = (self.settings.reader_line_height.clamp(145, 215) as f32) / 100.0;
        (font_size, line_height)
    }

    /// 正文一行的名义高度（px）：未吸附到设备像素，调用方按需用 `Window::pixel_snap` 吸附。
    fn reader_body_line_px(&self) -> f32 {
        let (font_size, line_height) = self.reader_body_font_metrics();
        font_size * line_height
    }

    /// 阅读区左缘（窗口坐标）：侧栏与列表栏之后；专注模式下两者都收起。
    fn reader_left(&self) -> f32 {
        if self.clip_focus_mode {
            return 0.0;
        }
        self.sidebar_spring.value.max(0.0) + self.content_w
    }

    /// 滚动到正文里的一段源码：先立即请求一次，再登记一次首帧渲染后的补发。
    pub(crate) fn reveal_body_source(&mut self, source: Range<usize>, cx: &mut Context<Self>) {
        self.try_reveal_body_source(&source, cx);
        if let Some(clip) = &mut self.clip_reader {
            clip.pending_body_reveal = Some(PendingBodyReveal {
                source,
                requested_at: Instant::now(),
                list_wait_frames: 0,
            });
        }
    }

    /// 正文已按当前 content.md 解析好时请求滚动（映射不到渲染文字就退到相邻块，
    /// 仍不行则不滚）；还没解析出来则什么都不做，由 `drive_pending_body_reveal` 稍后补发。
    fn try_reveal_body_source(&self, source: &Range<usize>, cx: &mut Context<Self>) {
        let Some(clip) = &self.clip_reader else {
            return;
        };
        let (Some(tv), Some(md)) = (clip.tv_state.clone(), clip.markdown.as_deref()) else {
            return;
        };
        tv.update(cx, |state, cx| {
            let rendered = state.rendered_text();
            if rendered.source() != md {
                return;
            }
            // 绝大多数情况目标本身就能映射，这时不必再解析全文找相邻块。
            let mapped = rendered.range_for_source(source.clone()).or_else(|| {
                reveal_fallback_blocks(md, source)
                    .into_iter()
                    .find_map(|block| rendered.range_for_source(block))
            });
            if let Some(range) = mapped {
                let _ = state.reveal_range(range, cx);
            }
        });
    }

    /// 在正文渲染时消费一次待补发的定位：等正文已按当前内容解析、且列表至少渲染过一帧，
    /// 补发后即清除；超时或没有正文视图时放弃。
    ///
    /// 只在「已解析、只差列表渲染」时请求下一帧，且有帧数上限。等解析期间不轮询：
    /// 解析落地（成功或报错）时 `TextViewState` 会通知，`rebuild_clip_text_view` 里的
    /// 观察者随即触发重绘，自然会再走到这里。
    fn drive_pending_body_reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(clip) = &mut self.clip_reader else {
            return;
        };
        let Some(pending) = &mut clip.pending_body_reveal else {
            return;
        };
        let expired = pending.requested_at.elapsed() > BODY_REVEAL_WAIT;
        let (Some(tv), false) = (clip.tv_state.clone(), expired) else {
            clip.pending_body_reveal = None;
            return;
        };
        let (parsed_current, list_rendered) = {
            let state = tv.read(cx);
            let rendered = state.rendered_text();
            let parsed_current = clip
                .markdown
                .as_deref()
                .is_some_and(|md| rendered.source() == md);
            (parsed_current, state.list_state().item_count() > 0)
        };
        if !parsed_current {
            return;
        }
        if !list_rendered {
            let out_of_frames = pending.list_wait_frames >= BODY_REVEAL_LIST_WAIT_FRAMES;
            if out_of_frames {
                clip.pending_body_reveal = None;
                return;
            }
            pending.list_wait_frames += 1;
            window.request_animation_frame();
            return;
        }
        let source = pending.source.clone();
        clip.pending_body_reveal = None;
        self.try_reveal_body_source(&source, cx);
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

    /// 顶栏归档按钮 / 快捷键共用：归档或取消归档当前剪藏。
    pub fn toggle_clip_archive(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = self.clip_reader.as_ref().and_then(|c| c.item.clone()) else {
            return false;
        };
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
                    let id = clip.id.clone();
                    if !raw.is_empty() {
                        let tags: Vec<String> = raw
                            .split(|c: char| c.is_whitespace() || c == ',' || c == '，')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned)
                            .collect();
                        if !tags.is_empty() {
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
        let mut outer = v_flex()
            .relative()
            .flex_1()
            .min_w(px(360.))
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
        let share_tip = format!("分享 / 导出（{k}⇧E）");
        let archive_tip = if is_archived {
            format!("取消归档（{k}⇧A）")
        } else {
            format!("归档（{k}⇧A）")
        };
        let more_tip = "更多操作".to_string();

        // ---------- 顶部 52px 工具栏：统一纯图标，低频操作收进「··· 更多」 ----------
        let mut header = h_flex()
            .h(px(52.))
            .pl(px(10.))
            .gap(px(4.))
            .flex_shrink_0()
            .items_center()
            .border_b_1()
            .border_color(p.divider)
            .bg(p.canvas);
        header = header.pr(px(if mac {
            14.0
        } else {
            14.0 + crate::WINDOW_CONTROLS_W
        }));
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
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_clip_archive(cx);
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

        outer = outer.child(header);

        let snapshot_mode = is_article
            && has_snapshot
            && self
                .clip_reader
                .as_ref()
                .map(|c| c.view_mode == ReaderViewMode::Snapshot)
                .unwrap_or(false);

        // 纯图标顶栏的悬停说明：自绘轻量气泡，避免依赖未挂载的全局 tooltip 宿主。
        // 网页快照模式下抑制向下伸入快照区的气泡，避免鼠标移过顶栏按钮触发整页闪白。
        let tip_base = if mac { 14.0 } else { 14.0 + crate::WINDOW_CONTROLS_W };
        let mut hover_tip: Option<(String, f32, bool)> = None;
        if crate::snapshot_webview::should_render_reader_hover_tip(
            snapshot_mode,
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
        let mut main_row = h_flex().flex_1().min_h(px(0.)).w_full().overflow_hidden();

        let main_body: AnyElement = if self
            .clip_reader
            .as_ref()
            .map(|c| c.loading)
            .unwrap_or(false)
        {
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
            } else {
                self.render_clipped_image_body(&item, cx)
            }
        } else {
            div().flex_1().h_full().into_any_element()
        };

        main_row = main_row.child(main_body);

        if is_article && anno_open {
            if let Some(item) = item_opt.clone() {
                main_row = main_row.child(self.render_annotations_sidebar(&item, window, cx));
            }
        }

        outer = outer.child(main_row);

        // ---------- 底部常驻快捷归类栏（标签 + 收藏夹） ----------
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

        // ---------- 排版设置弹层 ----------
        if is_article && typo_open {
            outer = outer.child(self.render_typography_popover(cx));
        }

        outer
    }

    /// 「纯净阅读 | 网页快照」分段切换（样式与设置页分段控件一致）。
    fn reader_view_mode_toggle(&self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let current = self
            .clip_reader
            .as_ref()
            .map(|c| c.view_mode)
            .unwrap_or(ReaderViewMode::Clean);
        let mut seg = h_flex().p(px(2.)).gap(px(2.)).rounded(px(10.)).bg(p.subtle);
        for (id, label, value) in [
            ("rvm:clean", "纯净阅读", ReaderViewMode::Clean),
            ("rvm:snapshot", "网页快照", ReaderViewMode::Snapshot),
        ] {
            let active = current == value;
            let mut tab = div()
                .id(id)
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
                .text_color(if active { p.text } else { p.text_secondary })
                .cursor_pointer()
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_reader_view_mode(value, cx);
                }));
            if active {
                tab = tab.bg(p.raised).shadow(pill_shadow(p.is_dark));
            }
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
        clip.bottom_folder_open = false;
        cx.notify();
    }

    fn render_article_body(
        &mut self,
        item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let max_w: f32 = match self.settings.reader_width.as_str() {
            "narrow" => 620.0,
            "wide" => 880.0,
            _ => 740.0,
        };
        let (font_size, line_height) = self.reader_body_font_metrics();

        let dir = self.clip_reader.as_ref().and_then(|c| c.dir.clone());
        let tv_state = self.clip_reader.as_ref().and_then(|c| c.tv_state.clone());

        // 插入 / 删除后的定位补发（首帧渲染后一次）
        self.drive_pending_body_reveal(window, cx);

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
                            let fallback = clip
                                .markdown
                                .as_deref()
                                .and_then(|m| m.get(range.clone()))
                                .unwrap_or("");
                            let quote = if !text.trim().is_empty() {
                                text.trim().to_string()
                            } else {
                                fallback.trim().to_string()
                            };
                            if !quote.is_empty() {
                                clip.pending_sel = Some(PendingSelection {
                                    start: range.start,
                                    end: range.end,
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

        // 标题与元信息区（不随滚动丢弃层级，紧凑置顶）
        let mut head_box = v_flex()
            .w_full()
            .max_w(px(max_w))
            .px(px(28.))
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

        if failed_count > 0 {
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
                                "提示：有 {failed_count} 张外链图片未能本地化（保留原远程链接）"
                            )),
                    ),
            );
        }

        col = col.child(head_box);

        // 状态化虚拟滚动 Markdown 正文（高亮条已移至窗口根层 absolute 悬浮，彻底零抖动）
        if let Some(state) = tv_state {
            let image_dir = dir.clone();
            let image_overrides = self
                .clip_reader
                .as_ref()
                .map(|c| c.image_overrides.clone())
                .unwrap_or_default();
            let video_dir = dir.clone();
            let (video_job_tx, video_pending) = self.bg.forwarder();
            let base_url = source_url_for_links.clone();
            let tv_style = TextViewStyle::default().paragraph_gap(rems(BODY_PARAGRAPH_GAP_REMS));
            let reader_view = div()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .max_w(px(max_w))
                .px(px(28.))
                .pb(px(28.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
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
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        // 右键任意块：弹出「插入」胶囊
                        cx.stop_propagation();
                        this.open_body_context_menu(ev.position, window, cx);
                    }),
                )
                .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| {
                    // 正文滚动时自动收起悬浮标注条，避免与选区错位漂移
                    if let Some(c) = &mut this.clip_reader {
                        // 用户手动滚动后不再补发插入 / 删除后的定位，避免抢滚动
                        c.pending_body_reveal = None;
                        if c.pending_sel.is_some() {
                            c.pending_sel = None;
                            c.sel_popover_pos = None;
                            cx.notify();
                        }
                    }
                }))
                .child(
                    TextView::new(&state)
                        .scrollable(true)
                        .selectable(true)
                        .style(tv_style)
                        .markdown_extensions(crate::math::extensions())
                        .size_full()
                        .text_size(px(font_size))
                        .line_height(relative(line_height))
                        .image_source(move |uri: &SharedUri| {
                            let dest = uri.to_string();
                            if dest.contains("://") {
                                return ImageSource::from(dest);
                            }
                            if let Some(static_frame) = image_overrides.get(dest.as_str()) {
                                return ImageSource::from(static_frame.clone());
                            }
                            match &image_dir {
                                // 本地图片先 percent-decode（%20 等），并校验 canonical 路径仍在文章目录内。
                                Some(dir) => match crate::reader_frames::safe_local_join(dir, &dest) {
                                    Some(path) => ImageSource::from(path),
                                    None => ImageSource::from(dest),
                                },
                                None => ImageSource::from(dest),
                            }
                        })
                        .on_link_click(move |url: &SharedString, ev: &ClickEvent, _, cx| {
                            // 右键留给「插入」胶囊，不打开链接
                            let is_right_click = matches!(
                                ev,
                                ClickEvent::Mouse(click) if click.up.button == MouseButton::Right
                            );
                            if is_right_click {
                                return;
                            }
                            // 文章内的本地视频交给系统默认播放器，不走浏览器。
                            if let Some(local) =
                                local_video_path(url.as_ref(), video_dir.as_deref())
                            {
                                if let Some(path) = local {
                                    video_pending.fetch_add(1, Ordering::Relaxed);
                                    let _ = video_job_tx.send(Job::OpenPath(path));
                                }
                                return;
                            }
                            if let Some(target) = resolve_link_url(url.as_ref(), base_url.as_deref())
                            {
                                cx.open_url(&target);
                            }
                        }),
                );
            col = col.child(reader_view);
        }

        col
    }

    /// 窗口根层悬浮划词标注条（Cubox 风格双层紧凑胶囊：上层 5 色点 + 下层高亮/批注/复制，零页面抖动）。
    pub fn render_selection_popover(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if self.space != crate::AppSpace::Clips {
            return None;
        }
        if self.quiet_dialog.is_some()
            || self.insert_dialog.is_some()
            || self.clip_body_edit_pending()
            || self.dialog.is_some()
            || self.pair_open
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

        let pop_w = 236.0f32;
        let pop_h = 78.0f32;
        let reader_left = self.reader_left();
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
        let sel_range = (sel_snap.start, sel_snap.end);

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
        let action_pill = action_pill_shell(&p)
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
            .child(insert_action_button("rp:sel-insert", &p).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_insert_dialog(Some(sel_range), InsertSide::After, window, cx);
                }),
            ))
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
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if let Some(ix) = this.items.iter().position(|i| i.id == id) {
                    this.open_preview(ix);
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
            .w(px(276.))
            .h_full()
            .flex_shrink_0()
            .bg(p.sidebar)
            .border_l_1()
            .border_color(p.divider)
            .overflow_hidden();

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

        if !item.inserts.is_empty() {
            list = list.child(
                div()
                    .pt(px(8.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_secondary)
                    .child(format!("插入内容（{}）", item.inserts.len())),
            );
            for ins in &item.inserts {
                let kind_label = match ins.kind {
                    InsertKind::Text => "文字",
                    InsertKind::Image => "图片",
                    InsertKind::Video => "视频",
                };
                let article_id = item.id.clone();
                let insert_id = ins.id.clone();
                list = list.child(
                    h_flex()
                        .id(format!("rp:ins-card:{}", ins.id))
                        .p(px(8.))
                        .gap(px(8.))
                        .rounded(px(10.))
                        .bg(p.raised)
                        .border_1()
                        .border_color(p.border)
                        .items_center()
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(5.))
                                .bg(p.subtle)
                                .flex_shrink_0()
                                .text_size(px(10.5))
                                .text_color(p.text_secondary)
                                .child(kind_label),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .text_size(px(12.))
                                .text_color(p.text)
                                .text_ellipsis()
                                .child(crate::ui::insert_modal::insert_summary_line(
                                    &ins.markdown,
                                    ins.file.as_deref(),
                                )),
                        )
                        .child(
                            div()
                                .id(format!("rp:ins-del:{}", ins.id))
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .text_color(p.text_tertiary)
                                .hover(|s| s.text_color(p.danger))
                                .cursor_pointer()
                                .child("删除")
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.remove_article_insert(
                                        article_id.clone(),
                                        insert_id.clone(),
                                    );
                                    cx.notify();
                                })),
                        ),
                );
            }
        }

        panel.child(list)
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
            tags_row = tags_row.child(
                div()
                    .id("rp:add-tag-btn")
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .hover(|s| s.bg(p.hover).text_color(p.text_secondary))
                    .child("添加标签…")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.start_bottom_tag_input(window, cx);
                    })),
            );
        }

        let is_article = item.kind == ItemKind::Article;
        let body_loaded = self
            .clip_reader
            .as_ref()
            .is_some_and(|c| c.id == item.id && c.markdown.is_some());
        let can_insert_at_end = is_article && body_loaded && !self.clip_body_edit_pending();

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
            .when(can_insert_at_end, |bar| {
                bar.child(
                    h_flex()
                        .id("rp:insert-end-btn")
                        .h(px(24.))
                        .px(px(8.))
                        .gap(px(5.))
                        .flex_shrink_0()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .items_center()
                        .hover(|s| s.bg(p.hover))
                        .child(icon_el(IconName::Plus, 13., p.text_tertiary))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.text_secondary)
                                .child("插入到文末"),
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.open_insert_dialog(None, InsertSide::After, window, cx);
                        })),
                )
            })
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
            let mut pop = v_flex()
                .absolute()
                .right(px(12.))
                .bottom(px(42.))
                .w(px(220.))
                .max_h(px(260.))
                .p(px(6.))
                .gap(px(2.))
                .rounded(px(crate::palette::RADIUS_CARD))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .shadow(popup_shadow(p.is_dark))
                .occlude()
                .overflow_y_scrollbar()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

            if folders.is_empty() {
                pop = pop.child(
                    div()
                        .p(px(8.))
                        .text_size(px(12.))
                        .text_color(p.text_tertiary)
                        .child("暂无收藏夹，可在左侧栏新建"),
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
            bar = bar.child(pop);
        }

        bar
    }

    fn render_typography_popover(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let fs = self.settings.reader_font_size;
        let lh = self.settings.reader_line_height;
        let rw = self.settings.reader_width.clone();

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
        let inspector = if self.inspector_collapsed {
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

        let panel = v_flex()
            .w_full()
            .max_h(px(max_h))
            .overflow_y_scrollbar()
            .p(px(12.))
            .gap(px(10.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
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

pub(crate) fn clip_source_line(item: &Item) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(site) = site_name(item.source_url.as_deref()) {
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
    if let Some(date) = item
        .published_at
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(date.to_string());
    }
    if item.reading_min > 0 {
        parts.push(format!("{} 分钟", item.reading_min));
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn switching_article_starts_without_pending_body_edit() {
        let state = ClipReaderState::loading("cap_x".to_string());
        assert!(!state.body_edit_pending, "新打开的文章不能继承正文编辑锁");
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
    fn local_video_links_map_into_item_dir() {
        let dir = std::path::Path::new("/lib/2026/12/cap_1");
        assert_eq!(
            local_video_path("files/video/abcd1234.mp4", Some(dir)),
            Some(Some(dir.join("files/video/abcd1234.mp4")))
        );
        assert_eq!(
            local_video_path(" ./files/video/abcd1234.mov ", Some(dir)),
            Some(Some(dir.join("files/video/abcd1234.mov")))
        );
        assert_eq!(
            local_video_path("files/video/abcd1234.mp4", None),
            Some(None),
            "没有条目目录时也不应当成网页链接打开"
        );
        assert_eq!(
            local_video_path("files/video/../../etc/passwd", Some(dir)),
            Some(None)
        );
        assert_eq!(local_video_path("files/inline/a.png", Some(dir)), None);
        assert_eq!(
            local_video_path("https://example.com/files/video/a.mp4", Some(dir)),
            None
        );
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
            vec!["rp:share", "rp:archive", "rp:more"]
        );
        assert_eq!(
            visible_reader_tools(true, false),
            vec!["rp:origin", "rp:share", "rp:archive", "rp:more"]
        );
        let full = visible_reader_tools(true, true);
        assert_eq!(full.len(), 6);
        assert_eq!(full[5], "rp:more");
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
    fn heading_directly_followed_by_paragraph_is_two_blocks() {
        assert_eq!(block_slices("# 标题\n正文紧跟\n"), vec!["# 标题", "正文紧跟"]);
    }

    #[::core::prelude::v1::test]
    fn list_and_table_are_single_blocks() {
        let md = "- 一\n- 二\n\n  续行\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\n尾段";
        assert_eq!(
            block_slices(md),
            vec![
                // 松散列表的 mdast 范围带上末尾换行；core 按空行分块，After(end) 仍落在续行之后。
                "- 一\n- 二\n\n  续行\n",
                "| a | b |\n| - | - |\n| 1 | 2 |",
                "尾段"
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn fenced_code_with_blank_line_is_one_block() {
        let md = "前\n\n```rust\nfn a() {}\n\nfn b() {}\n```\n\n后\n";
        assert_eq!(
            block_slices(md),
            vec!["前", "```rust\nfn a() {}\n\nfn b() {}\n```", "后"]
        );
    }

    #[::core::prelude::v1::test]
    fn image_and_video_link_lines_are_own_blocks() {
        let md = "段落一\n\n![](files/inline/a.png)\n\n[▶ 名称](files/video/x.mp4)\n\n段落二\n";
        assert_eq!(
            block_slices(md),
            vec![
                "段落一",
                "![](files/inline/a.png)",
                "[▶ 名称](files/video/x.mp4)",
                "段落二"
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn first_block_starts_at_zero_and_last_without_newline_reaches_end() {
        let md = "开头\n\n结尾没有换行";
        let ranges = top_level_block_ranges(md).unwrap();
        assert_eq!(ranges.first().unwrap().start, 0);
        assert_eq!(ranges.last().unwrap().end, md.len());
    }

    #[::core::prelude::v1::test]
    fn multibyte_chinese_offsets_are_char_boundaries() {
        let md = "# 中文标题\n\n第一段：汉字、标点。\n\n第二段 ✓ emoji 🎉\n";
        let slices = block_slices(md);
        assert_eq!(
            slices,
            vec!["# 中文标题", "第一段：汉字、标点。", "第二段 ✓ emoji 🎉"]
        );
    }

    #[::core::prelude::v1::test]
    fn crlf_offsets_point_into_original_text() {
        let md = "# 标题\r\n\r\n段落一\r\n续行\r\n\r\n段落二\r\n";
        assert_eq!(
            block_slices(md),
            vec!["# 标题", "段落一\r\n续行", "段落二"]
        );
    }

    #[::core::prelude::v1::test]
    fn block_count_mismatch_cannot_locate() {
        let md = "一\n\n二\n\n三\n";
        assert_eq!(
            block_for_item(md, 1, 3),
            Some(TopLevelBlock {
                range: 5..8,
                is_paragraph: true,
            })
        );
        assert_eq!(block_for_item(md, 1, 4), None);
        assert_eq!(block_for_item(md, 1, 0), None);
        assert_eq!(block_for_item(md, 3, 3), None);
    }

    #[::core::prelude::v1::test]
    fn only_plain_text_paragraphs_count_as_paragraphs() {
        let md = "# 标题\n\n段落 **加粗** [链接](https://a.com)\n\n![](files/inline/a.png)\n\n\
                  [▶ 名称](files/video/x.mp4)\n\n- 列表\n\n> 引用\n\n```\ncode\n```\n\n\
                  | a |\n| - |\n| 1 |\n\n文字 ![](files/inline/b.png) 混排\n";
        let kinds: Vec<bool> = top_level_blocks(md)
            .expect("解析成功")
            .into_iter()
            .map(|block| block.is_paragraph)
            .collect();
        assert_eq!(
            kinds,
            vec![false, true, false, false, false, false, false, false, false]
        );
    }

    // ---------- 右键「插入」胶囊定位 ----------

    const LINE_H: f32 = 28.0;

    #[::core::prelude::v1::test]
    fn single_line_paragraph_line_top_is_block_top() {
        assert_eq!(paragraph_line_top(100.0, LINE_H, 115.0, LINE_H), Some(100.0));
    }

    #[::core::prelude::v1::test]
    fn multi_line_paragraph_picks_row_under_cursor() {
        // 三行段落，光标在第二行中间。
        assert_eq!(
            paragraph_line_top(100.0, LINE_H * 3.0, 100.0 + LINE_H * 1.5, LINE_H),
            Some(100.0 + LINE_H)
        );
    }

    #[::core::prelude::v1::test]
    fn cursor_on_row_boundary_belongs_to_lower_row() {
        assert_eq!(
            paragraph_line_top(100.0, LINE_H * 3.0, 100.0 + LINE_H * 2.0, LINE_H),
            Some(100.0 + LINE_H * 2.0)
        );
        // 光标落在段后间距里归到最后一行。
        assert_eq!(
            paragraph_line_top(100.0, LINE_H * 3.0, 100.0 + LINE_H * 3.0 + 5.0, LINE_H),
            Some(100.0 + LINE_H * 2.0)
        );
    }

    #[::core::prelude::v1::test]
    fn off_grid_paragraph_height_falls_back() {
        // 容差内（亚像素取整）仍可推算，行高按块高反推（57.5 / 2 = 28.75）。
        assert_eq!(
            paragraph_line_top(100.0, LINE_H * 2.0 + 1.5, 100.0 + LINE_H * 1.2, LINE_H),
            Some(100.0 + 28.75)
        );
        // 不是行高的近似整数倍：不可信。
        assert_eq!(paragraph_line_top(100.0, LINE_H * 2.0 + 9.0, 130.0, LINE_H), None);
        // 不足一行、行高非法。
        assert_eq!(paragraph_line_top(100.0, 10.0, 105.0, LINE_H), None);
        assert_eq!(paragraph_line_top(100.0, LINE_H, 105.0, 0.0), None);
    }

    /// 默认设置 15 × 1.75 = 26.25 的名义行高，1x 屏实际渲染为 26。
    const NOMINAL_LINE_H: f32 = 26.25;
    const SNAPPED_LINE_H: f32 = 26.0;

    #[::core::prelude::v1::test]
    fn long_paragraph_with_snapped_line_height_stays_on_grid() {
        // 12 行：按名义行高累计误差 3px，旧算法会退回默认；反推行高后仍可推算。
        let text_h = SNAPPED_LINE_H * 12.0;
        let cursor_y = 100.0 + SNAPPED_LINE_H * 10.5;
        assert_eq!(
            paragraph_line_top(100.0, text_h, cursor_y, NOMINAL_LINE_H),
            Some(100.0 + SNAPPED_LINE_H * 10.0)
        );
        // 2x 屏吸附到 26.5 也一样。
        let text_h = 26.5 * 20.0;
        assert_eq!(
            paragraph_line_top(100.0, text_h, 100.0 + 26.5 * 19.2, NOMINAL_LINE_H),
            Some(100.0 + 26.5 * 19.0)
        );
    }

    #[::core::prelude::v1::test]
    fn cursor_just_below_lower_row_top_picks_that_row() {
        // 8 行段落，光标在第 7 行（下标 7）行顶下方 1px：按名义行高会算进上一行。
        let text_h = SNAPPED_LINE_H * 8.0;
        let row_top = 100.0 + SNAPPED_LINE_H * 7.0;
        assert_eq!(
            paragraph_line_top(100.0, text_h, row_top + 1.0, NOMINAL_LINE_H),
            Some(row_top)
        );
        // 光标正好在行顶。
        assert_eq!(
            paragraph_line_top(100.0, text_h, row_top, NOMINAL_LINE_H),
            Some(row_top)
        );
    }

    #[::core::prelude::v1::test]
    fn tall_inline_row_in_snapped_paragraph_falls_back() {
        // 两行正文 + 一行被行内图片撑到 45px：反推行高 32.33，偏离名义值超出容差。
        let text_h = SNAPPED_LINE_H * 2.0 + 45.0;
        assert_eq!(paragraph_line_top(100.0, text_h, 120.0, NOMINAL_LINE_H), None);
    }

    #[::core::prelude::v1::test]
    fn very_long_paragraph_with_snapped_nominal_is_exact() {
        // 60 行，传入的行高已吸附（26.0）：行数不会差 1，行顶精确。
        let text_h = SNAPPED_LINE_H * 60.0;
        let cursor_y = 100.0 + SNAPPED_LINE_H * 45.5;
        assert_eq!(
            paragraph_line_top(100.0, text_h, cursor_y, SNAPPED_LINE_H),
            Some(100.0 + SNAPPED_LINE_H * 45.0)
        );
        // 最后一行。
        let cursor_y = 100.0 + SNAPPED_LINE_H * 59.9;
        assert_eq!(
            paragraph_line_top(100.0, text_h, cursor_y, SNAPPED_LINE_H),
            Some(100.0 + SNAPPED_LINE_H * 59.0)
        );
    }

    #[::core::prelude::v1::test]
    fn slightly_taller_row_still_trusted_keeps_cursor_in_its_row() {
        // 10 行，其中一行被撑高 4px：反推行高 26.4，偏差 0.4 仍在容差内。
        let text_top = 100.0;
        let text_h = SNAPPED_LINE_H * 10.0 + 4.0;
        let line_h = text_h / 10.0;
        // 取每行内部的点，避开行边界上的浮点舍入。
        let samples = (0..10).flat_map(|row| [0.1, 0.5, 0.9].map(|frac| row as f32 + frac));
        for rows_down in samples {
            let cursor_y = text_top + line_h * rows_down;
            let line_top = paragraph_line_top(text_top, text_h, cursor_y, SNAPPED_LINE_H)
                .expect("偏差在容差内应可推算");
            let within_row = line_top <= cursor_y && line_top > cursor_y - line_h;
            assert!(within_row, "cursor_y={cursor_y} line_top={line_top}");
        }
    }

    #[::core::prelude::v1::test]
    fn paragraph_text_height_subtracts_gap_except_last_item() {
        assert_eq!(paragraph_text_height(120.0, false, 15.2), 120.0 - 15.2);
        assert_eq!(paragraph_text_height(120.0, true, 15.2), 120.0);
    }

    #[::core::prelude::v1::test]
    fn pill_sits_above_line_or_cursor() {
        let viewport = (1400.0, 900.0);
        // 普通段落：胶囊底边在行顶上方 6px。
        let (_, top) = block_insert_pill_origin((800.0, 420.0), Some(400.0), 300.0, viewport);
        assert_eq!(top, 400.0 - 6.0 - BLOCK_INSERT_PILL_H);
        // 非段落 / 推算失败：胶囊底边在光标上方 10px。
        let (_, top) = block_insert_pill_origin((800.0, 420.0), None, 300.0, viewport);
        assert_eq!(top, 420.0 - 10.0 - BLOCK_INSERT_PILL_H);
    }

    #[::core::prelude::v1::test]
    fn pill_flips_below_cursor_near_top() {
        let viewport = (1400.0, 900.0);
        let (_, top) = block_insert_pill_origin((800.0, 80.0), Some(70.0), 300.0, viewport);
        assert_eq!(top, 80.0 + 24.0);
        let (_, top) = block_insert_pill_origin((800.0, 90.0), None, 300.0, viewport);
        assert_eq!(top, 90.0 + 24.0);
        // 恰好放得下时不翻。
        let fits = POPOVER_MIN_TOP + BLOCK_INSERT_PILL_H + 10.0;
        let (_, top) = block_insert_pill_origin((800.0, fits), None, 300.0, viewport);
        assert_eq!(top, POPOVER_MIN_TOP);
    }

    #[::core::prelude::v1::test]
    fn pill_centers_on_cursor_and_clamps_to_reader() {
        let viewport = (1400.0, 900.0);
        let (left, _) = block_insert_pill_origin((800.0, 420.0), None, 300.0, viewport);
        assert_eq!(left, 800.0 - BLOCK_INSERT_PILL_W * 0.5);
        // 贴阅读区左缘。
        let (left, _) = block_insert_pill_origin((305.0, 420.0), None, 300.0, viewport);
        assert_eq!(left, 312.0);
        // 贴窗口右缘。
        let (left, _) = block_insert_pill_origin((1395.0, 420.0), None, 300.0, viewport);
        assert_eq!(left, 1400.0 - BLOCK_INSERT_PILL_W - 12.0);
    }

    #[::core::prelude::v1::test]
    fn selection_popover_placement_unchanged() {
        // 与抽取前划词胶囊的判断一致：锚点 y ≥ 142 时放上方，否则翻到下方。
        assert_eq!(popover_top(142.0 - 10.0, 142.0 + 24.0, 78.0, 900.0), 142.0 - 88.0);
        assert_eq!(popover_top(141.0 - 10.0, 141.0 + 24.0, 78.0, 900.0), 141.0 + 24.0);
        // 下方也受窗口底部约束。
        assert_eq!(popover_top(100.0, 860.0, 78.0, 900.0), 900.0 - 78.0 - 56.0);
        assert_eq!(popover_left(500.0, 236.0, 300.0, 1400.0), 500.0 - 118.0);
    }

    #[::core::prelude::v1::test]
    fn hit_test_picks_item_under_pointer() {
        // 第 2..5 项依次排布，每项高 10px，从 y=100 开始。
        let bounds_for = |ix: usize| {
            let top = 100.0 + (ix as f32 - 2.0) * 10.0;
            Some(Bounds::new(point(px(0.), px(top)), size(px(50.), px(10.))))
        };
        assert_eq!(item_ix_at_y(px(95.), 2, 5, bounds_for), None, "首项之上");
        assert_eq!(item_ix_at_y(px(100.), 2, 5, bounds_for), Some(2));
        assert_eq!(item_ix_at_y(px(115.), 2, 5, bounds_for), Some(3));
        assert_eq!(item_ix_at_y(px(129.9), 2, 5, bounds_for), Some(4));
        assert_eq!(item_ix_at_y(px(130.), 2, 5, bounds_for), None, "末项之下");
        let unlaid = |ix: usize| (ix < 3).then(|| bounds_for(ix)).flatten();
        assert_eq!(item_ix_at_y(px(125.), 2, 5, unlaid), None, "未布局的项");
    }

    #[::core::prelude::v1::test]
    fn reveal_fallback_blocks_go_after_then_before() {
        let md = "a\n\nb\n\nc\n\nd\n\ne\n\nf\n";
        let target = 6..7; // c
        let slices: Vec<&str> = reveal_fallback_blocks(md, &target)
            .into_iter()
            .map(|r| &md[r])
            .collect();
        assert_eq!(slices, vec!["d", "e", "f", "b", "a"]);
    }

    #[::core::prelude::v1::test]
    fn inserted_block_reveal_at_start_middle_end() {
        let start = "插入\n\n一\n\n二\n";
        assert_eq!(inserted_block_reveal_range(start, 0, "插入"), Some(0..6));
        let middle = "一\n\n插入\n\n二\n";
        assert_eq!(inserted_block_reveal_range(middle, 5, "插入"), Some(5..11));
        let end = "一\n\n二\n\n插入\n";
        assert_eq!(inserted_block_reveal_range(end, 10, "插入"), Some(10..16));
        // 偏移漂移时取最近的同文块。
        let dup = "插入\n\n一\n\n插入\n";
        assert_eq!(inserted_block_reveal_range(dup, 12, "插入"), Some(13..19));
        assert_eq!(inserted_block_reveal_range(end, 10, ""), None);
    }

    /// 真实 `TextView` 渲染后，虚拟列表项数与这里解析出的顶层块数一致。
    struct BlockCountRoot {
        view: Entity<TextViewState>,
    }

    impl Render for BlockCountRoot {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(600.))
                .h(px(400.))
                .child(TextView::new(&self.view).scrollable(true).selectable(true).size_full())
        }
    }

    fn rendered_item_count(md: &str) -> usize {
        let mut cx = TestAppContext::single();
        cx.update(gpui_kit::base::init);
        let source = md.to_string();
        let (root, vcx) = cx.add_window_view(move |_, cx| BlockCountRoot {
            view: cx.new(|cx| TextViewState::markdown(&source, cx).selectable(true)),
        });
        let view = root.read_with(vcx, |root, _| root.view.clone());
        for _ in 0..5 {
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
        }
        view.read_with(vcx, |state, _| {
            assert_eq!(state.rendered_text().source(), md, "正文已解析完成");
            state.list_state().item_count()
        })
    }

    #[::core::prelude::v1::test]
    fn text_view_item_count_matches_parsed_blocks() {
        let long_paragraphs: String = (0..120)
            .map(|ix| format!("第 {ix} 段，用于超过同步解析上限的长正文。"))
            .collect::<Vec<_>>()
            .join("\n\n");
        assert!(long_paragraphs.len() > 4096);
        let samples = [
            "# 标题\n正文紧跟\n\n- 一\n- 二\n\n  续行\n\n| a | b |\n| - | - |\n| 1 | 2 |\n",
            "前\n\n```rust\nfn a() {}\n\nfn b() {}\n```\n\n后",
            "段落\n\n![](files/inline/a.png)\n\n[▶ 视频](files/video/x.mp4)\n\n尾",
            "<div>\n原始 HTML 块\n</div>\n\n[ref]: https://example.com\n\n引用 [ref]\n",
            "$$\nx^2\n$$\n\n价格 $5 和 $10 之间\n",
            "---\ntitle: 不是 frontmatter\n---\n\n正文\n",
            "脚注[^1]\n\n[^1]: 脚注内容\n\n> 引用块\n> 第二行\n",
            "# 中文标题\r\n\r\n段落一\r\n\r\n段落二",
            long_paragraphs.as_str(),
        ];
        for md in samples {
            let parsed = top_level_block_ranges(md).expect("解析成功").len();
            assert_eq!(rendered_item_count(md), parsed, "样本：{md:?}");
        }
    }

    #[::core::prelude::v1::test]
    fn removal_reveal_targets_next_or_last_block() {
        // 三种删除之后的正文都是它。
        let md = "一\n\n二\n";
        let revealed = |removed_offset| removal_reveal_range(md, removed_offset).map(|r| &md[r]);
        // 原文 "一\n\n删\n\n二\n"，删中间块（起点 5）后：
        assert_eq!(revealed(5), Some("二"));
        // 原文 "一\n\n二\n\n删\n"，删末尾块（起点 10）后：
        assert_eq!(revealed(10), Some("二"));
        // 删开头块后定位新的第一块。
        assert_eq!(revealed(0), Some("一"));
    }
}
