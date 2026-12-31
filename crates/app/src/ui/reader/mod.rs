//! 网页剪藏模式第三栏：常驻沉浸阅读器 + 划词高亮与批注 + 底部快捷归类栏 + 网页单图预览。

use std::{cell::Cell, collections::HashMap, path::PathBuf, rc::Rc};
use web_time::{Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{
    Input, InputEvent, InputState, Textarea, TextareaState,
};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::{
    MarkdownExtensions, RangeHighlight, TextView, TextViewState, TextViewStyle,
};
use gpui_kit::component::{h_flex, v_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use crate::api::{Highlight, HighlightOp, Item, ItemId, ItemKind, ItemStatus, Patch};
use fullfold_core::highlight::HighlightStyle;
use crate::bg::Job;
use crate::palette::{alpha_mul, folder_color, transparent};
use crate::site_name;
use crate::ui::menu::list_natural_height;
use crate::ui::widgets::*;
use crate::AppView;
mod quiet_banner;
#[cfg(test)]
pub(crate) use quiet_banner::{quiet_banner_kind, QuietBannerKind};

/// 兼容旧调用：8 色双主题柔色背景统一取单一真相源色板。
#[cfg(test)]
pub(crate) fn highlight_hsla(name: &str, is_dark: bool) -> Hsla {
    annotations::palette::background(name, is_dark)
}

/// 兼容旧调用：色板圆点色。
#[cfg(test)]
pub(crate) fn highlight_dot_hsla(name: &str) -> Hsla {
    annotations::palette::dot(name)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingSelection {
    pub start: usize,
    pub end: usize,
    pub quote: String,
}

/// 纯净阅读左缘刻度条的一条标题。
#[derive(Clone, Debug, PartialEq, Eq)]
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
    extract_toc_with_spans(markdown).0
}

/// 单次 mdast 解析同时产出目录与顶层块字节区间（展示层滚动锚/目录共用，避免重复全量解析）。
pub(crate) fn extract_toc_with_spans(
    markdown: &str,
) -> (Vec<TocEntry>, Vec<std::ops::Range<usize>>) {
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
        return (Vec::new(), Vec::new());
    };
    let mut out = Vec::new();
    let mut spans = Vec::with_capacity(root.children.len());
    for (ix, node) in root.children.iter().enumerate() {
        let span = node
            .position()
            .map(|p| {
                let start = p.start.offset.min(markdown.len());
                let end = p.end.offset.min(markdown.len());
                start..end.max(start)
            })
            .unwrap_or(0..0);
        spans.push(span);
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
    (out, spans)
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

/// 正文列左右内边距：滚动条由 TextView 内建、贴自身右缘绘制，滚动视口必须拉满
/// 整个面板，滚动条才能贴住面板右缘；文字排版宽度用内边距还原成原先
/// 「居中 `max_w` 列 + 两侧 `side_pad`」的几何，换行位置不变。
///
/// 两侧内边距必须等宽：折叠态目录只是左缘刻度条，不占布局宽度；目录卡展开时
/// 绝对定位悬浮，绝不能再把正文整体推向右側（窄窗尤其明显）。
fn reader_column_pads(pane_w: f32, content_max_w: f32, side_pad: f32) -> (f32, f32) {
    let gutter = ((pane_w - content_max_w) * 0.5).max(0.0);
    (gutter + side_pad, gutter + side_pad)
}

/// 窄于该宽度时按紧凑档给刻度条留对称侧距（不再为目录卡预留左槽）。
const COMPACT_PANE_W: f32 = 780.0;
/// 阅读器底部快捷归类栏高度（与 `bottom.rs` 实渲染高度同源）。
pub(crate) const READER_BOTTOM_BAR_H: f32 = 38.0;
/// 紧凑档对称侧距（刻度条贴在左缘 28px 内）。
const COMPACT_SIDE_PAD: f32 = 32.0;
/// 常规档左右内边距（右侧 28 为滚动条让位，见 `reader_column_pads`）。
const REGULAR_SIDE_PAD: f32 = 28.0;

/// 正文列在给定面板宽度下的对称侧距：窄窗 32、常规 28。
fn reader_side_pad(pane_w: f32) -> f32 {
    if pane_w < COMPACT_PANE_W {
        COMPACT_SIDE_PAD
    } else {
        REGULAR_SIDE_PAD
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
    /// 快照文件存在待按需校验 / 已在飞请求；未校验前不暴露路径。
    pub snapshot_available: bool, pub snapshot_pending: bool,
    pub markdown: Option<String>,
    /// 视频条目的可播放状态（非视频恒为 `None`）。
    pub video: Option<crate::bg::ReaderVideoState>,
    pub error: Option<String>,
    /// 旧剪藏公开内容被隔离时的原因；用于展示重新剪藏提示。
    pub quarantine: Option<fullfold_core::QuarantineReason>,
    pub loading: bool,
    pub tv_state: Option<Entity<TextViewState>>,
    pub _tv_sub: Option<Subscription>,
    pub was_selecting: bool,
    pub sync_sel_frames: u8,
    /// 正文滚动事件登记的一次「补 1 帧」标记：由正文渲染帧安全消费，
    /// 不在事件回调里调用 `window.request_animation_frame()`（空渲染栈会 panic）。
    pub scroll_followup_frame: bool,
    /// 上一次渲染记录的块内滚动像素（用于检测同块内滚动/跳转，驱动边注随文补帧）。
    pub last_scroll_px: i32,
    pub active_hl_color: String,
    /// 下次划词默认画笔样式（与颜色一起跨文章保留）。
    pub active_hl_style: HighlightStyle,
    pub sel_anchor_pos: Option<Point<Pixels>>,
    pub pending_sel: Option<PendingSelection>,
    /// 当前点击/激活的已有标注：驱动单行浮条与右侧边注卡强调。
    pub active_hl_id: Option<String>,
    /// 浮条是否还开着（编辑态专注于批注时收起）。
    pub active_hl_pill_open: bool,
    /// 悬停正文标注 / 边注卡时联动提亮的标注 ID。
    pub hovered_hl_id: Option<String>,
    /// 收拢态悬停 300ms 后的手边轻预览目标。
    pub peek_hl_id: Option<String>,
    /// 悬停计时代数：移开或换行后旧计时器自动作废。
    pub hover_gen: u64,
    /// 当前唯一的悬停计时意图（显示某条预览 / 收起预览 / 空闲）；重复移动不重启计时。
    pub hover_wait: AnnotationHoverWait,
    /// 上一帧是否展示随文边注（供 devtools / 布局判定）。
    pub margin_visible: bool,
    /// 随文边注锚定区与底部「仅网页快照」未锚定区的独立滚动句柄。
    pub margin_anchored_scroll: ScrollHandle,
    pub margin_unanchored_scroll: ScrollHandle,
    /// 上一次将激活边注卡自动滚入视野时的标注 ID（避免每帧把用户手动滚动拉回）。
    pub margin_scrolled_active_id: Option<String>,
    /// 窄窗标注抽屉的滚动句柄与上次自动定位的标注 ID。
    pub anno_sheet_scroll: ScrollHandle,
    pub anno_sheet_scrolled_active_id: Option<String>,
    /// 窄窗右侧标注抽屉滑入进度（0 隐藏在右缘外，1 完全落位）。
    pub anno_drawer_anim: crate::motion::Tween,
    /// 取消批注编辑（点取消按钮）：吃掉随后可能到达的 Blur 失焦暂存，丢弃当前草稿。
    pub hl_note_cancel: bool,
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
    pub bottom_folder_open: bool,
    /// 底栏标签超过 6 个时，是否已展开显示全部。
    pub bottom_tags_expanded: bool,
    pub tag_input: Option<(Entity<InputState>, Subscription)>,
    /// 正在编辑批注的标注 + 多行输入（Enter 保存、Shift+Enter 换行）。
    pub editing_hl: Option<(String, Entity<TextareaState>, Subscription)>,
    /// 当前文章的划词高亮 / 批注撤销栈（快照整组 highlights）。
    pub hl_history: HighlightHistory,
    /// TextView 的 Markdown 异步解析尚未提交时挂起的高亮同步：
    /// 挂载时同步一次必然拿不到渲染文本，解析提交后必须再同步一次才能画出底色。
    pub hl_sync_pending: bool,
    /// 正文本地动图 URI -> 静态首帧缓存路径（避免 GPUI 全帧解码）。
    pub image_overrides: HashMap<String, PathBuf>,
    /// 正文图片缺失尺寸的文件头探测兜底（本地图片真实像素 + 远程占位图 640×360）。
    pub image_dimensions: HashMap<String, (u32, u32)>,
    /// 社交图集底部迷你缩略图映射（dest -> ≤128px 缓存 JPEG），后台预生成。
    pub social_thumbs: HashMap<String, PathBuf>,
    /// 正在拖拽调宽的正文图片（根层鼠标事件驱动、即时预览）。
    pub image_width_drag: Option<ImageWidthDrag>,
    /// 调宽松手后的百分比轻提示（短暂淡出）。
    pub image_width_hint: Option<ImageWidthHint>,
    /// 鼠标悬停中的正文图片外圈目标 `(item_id, start)`：驱动四角透明折角显隐。
    pub image_hover_target: Option<(ItemId, usize)>,
    /// 悬停中的具体折角；None 表示悬停在图片画面本体上。
    pub image_hover_corner: Option<ImageCorner>,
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
    /// 目录展开进度（0 收起，1 展开）；支持中途反向与减弱动态瞬时落位。
    pub toc_anim: crate::motion::Tween,
    /// 移出后的延迟收起代数：再次进入或重新移出都会递增以取消旧计时器。
    pub toc_close_gen: u64,
    /// 指针已移出、等待延迟收起；期间卡片保持展开且可重新进入取消。
    pub toc_close_pending: bool,
    /// 阅读视口实测高度（工具栏下方、底栏上方）；0 表示尚未测量。
    pub toc_body_h: Rc<Cell<f32>>,
    /// 首屏标题/作者区实测高度；0 表示尚未测量或该正文无头部。
    pub toc_head_h: Rc<Cell<f32>>,
    /// 目录卡内部独立滚动句柄；长目录展开时只滚自身、不带动正文。
    pub toc_scroll: gpui_kit::ScrollHandle,
    /// 上次自动滚到可见的当前章节下标；避免逐帧覆盖用户手动滚目录。
    pub toc_scroll_anchor: Option<usize>,
    /// 当前展开内联八色板的标注 ID（仅按需展开，不再常驻八色点）。
    pub anno_palette_id: Option<String>,
    /// 打开后要定位并滚到的搜索词（来自 Ctrl+K 正文命中 / 就地搜索）；
    /// 正文解析就绪后消费一次即清。
    pub pending_find: Option<String>,
    /// 打开后要定位的批注高亮 ID（来自 Ctrl+K 批注命中）；正文解析就绪后消费一次即清。
    pub pending_highlight: Option<String>,
    /// 从图库出处/剪藏配图跳回时待滚到的正文配图目标；消费一次即清。
    pub pending_image_focus: Option<String>,
    /// 刚定位到的正文配图（短暂外圈强调）；超时或换文章清除。
    pub focused_image_dest: Option<String>,
    /// 定位高亮代次：连续跳转时旧计时器作废。
    pub image_focus_epoch: u64,
    /// 页内查找条（纯净阅读 ⌘/Ctrl+F）：输入实体 + 命中运行态。
    pub find: ReaderFind,
    /// 最近一帧的逻辑滚动位置（块下标），E2E 取证与目录跟随共用。
    pub last_scroll_top: Option<usize>,
    /// 正文配图的图库入库状态与在飞请求（切文重置）。
    pub image_adopt: crate::image_adopt::ImageAdoptState,
    /// X / 小红书多图轮播图集当前展示下标（切文/切图重置展开态）。
    pub social_media_ix: usize,
    /// 社交图集当前长图是否已展开显示全长（切文/切图复位；收起回到图顶）。
    pub social_deck_expanded: bool,
    /// 三类网页模板的交互状态（切文/提交/加载失败时重置）。
    pub template_state: TemplateViewState,
}

impl ClipReaderState {
    /// 目录当前是否处于展开目标：悬停、固定或移出后的延迟收起期内，且未被 Esc / 外点压下。
    pub(crate) fn toc_open(&self) -> bool {
        (self.toc_hovered || self.toc_pinned || self.toc_close_pending)
            && !self.toc_dismissed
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

/// 划词高亮与批注的轻量撤销/重做栈。
///
/// 以整组 `Vec<Highlight>` 快照入栈：新建、改色、换样式、修改批注、删除全部走同一条
/// 当前文章历史；每个快照带稳定步骤 ID，供删除 Toast 精确绑定被删的那一步。
#[derive(Clone, Default)]
pub(crate) struct HighlightHistory {
    undo: Vec<HighlightSnapshot>,
    redo: Vec<HighlightSnapshot>,
    next_step: u64,
}

#[derive(Clone)]
struct HighlightSnapshot {
    id: u64,
    highlights: Vec<Highlight>,
}

const HL_HISTORY_CAP: usize = 60;

impl HighlightHistory {
    /// 改动前记录当前状态；新改动会清空重做链。
    pub(crate) fn record(&mut self, current: &[Highlight]) {
        let _ = self.record_step(current);
    }

    /// 记录一步并返回该步的稳定 ID（供 Toast 绑定）；与上一步完全相同时不重复入栈。
    pub(crate) fn record_step(&mut self, current: &[Highlight]) -> Option<u64> {
        if self
            .undo
            .last()
            .is_some_and(|last| last.highlights == current)
        {
            return None;
        }
        self.next_step = self.next_step.saturating_add(1);
        let id = self.next_step;
        self.undo.push(HighlightSnapshot {
            id,
            highlights: current.to_vec(),
        });
        if self.undo.len() > HL_HISTORY_CAP {
            self.undo.remove(0);
        }
        self.redo.clear();
        Some(id)
    }

    /// 撤销：返回上一份快照，并把当前状态压入重做链。
    pub(crate) fn undo(&mut self, current: &[Highlight]) -> Option<Vec<Highlight>> {
        let prev = self.undo.pop()?;
        self.redo.push(HighlightSnapshot {
            id: prev.id,
            highlights: current.to_vec(),
        });
        Some(prev.highlights)
    }

    /// 重做：返回下一份快照，并把当前状态压回撤销链。
    pub(crate) fn redo(&mut self, current: &[Highlight]) -> Option<Vec<Highlight>> {
        let next = self.redo.pop()?;
        self.undo.push(HighlightSnapshot {
            id: next.id,
            highlights: current.to_vec(),
        });
        Some(next.highlights)
    }

    /// 当前栈顶可撤销步骤 ID（Toast 绑定校验使用）。
    pub(crate) fn top_undo_step(&self) -> Option<u64> {
        self.undo.last().map(|step| step.id)
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

/// 收拢态批注悬停的唯一在途意图。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) enum AnnotationHoverWait {
    #[default]
    Idle,
    ShowPeek(String),
    HidePeek,
}

impl ClipReaderState {
    /// 仅在悬停意图变化时推进代次并返回新计时器代号；同一意图上的鼠标抖动不重置计时。
    pub(crate) fn advance_annotation_hover_wait(
        &mut self,
        desired: AnnotationHoverWait,
    ) -> Option<u64> {
        if self.hover_wait == desired {
            return None;
        }
        let has_timer = desired != AnnotationHoverWait::Idle;
        self.hover_wait = desired;
        self.hover_gen = self.hover_gen.wrapping_add(1);
        has_timer.then_some(self.hover_gen)
    }

    /// 取消在途悬停计时（打开标注层、进入预览卡、点击等状态变化时调用）。
    pub(crate) fn cancel_annotation_hover_wait(&mut self) {
        if self.hover_wait != AnnotationHoverWait::Idle {
            self.hover_wait = AnnotationHoverWait::Idle;
            self.hover_gen = self.hover_gen.wrapping_add(1);
        }
    }

    /// 正文滚动事件只做状态清理并登记一次补帧标记：
    /// 临时浮条 / 预览立即收起，补帧请求留到 render_article_body 的安全上下文消费，
    /// 避免在事件回调中调用 `window.request_animation_frame()` 触发空渲染栈 panic。
    pub(crate) fn note_article_scroll(&mut self) {
        if self.pending_sel.is_some()
            || self.active_hl_pill_open
            || self.peek_hl_id.is_some()
            || self.hovered_hl_id.is_some()
        {
            self.pending_sel = None;
            self.active_hl_pill_open = false;
            self.peek_hl_id = None;
            self.hovered_hl_id = None;
            self.hover_wait = AnnotationHoverWait::Idle;
            self.hover_gen = self.hover_gen.wrapping_add(1);
        }
        self.scroll_followup_frame = true;
    }

    /// 在正文渲染帧消费滚动补帧标记：一次滚动只补一帧，停止滚动后不会自激刷新。
    pub(crate) fn take_scroll_followup_frame(&mut self) -> bool {
        std::mem::take(&mut self.scroll_followup_frame)
    }

    pub fn loading(id: ItemId) -> Self {
        Self {
            id,
            item: None,
            dir: None,
            snapshot: None,
            snapshot_available: false, snapshot_pending: false,
            markdown: None,
            video: None,
            error: None,
            quarantine: None,
            loading: true,
            tv_state: None,
            _tv_sub: None,
            was_selecting: false,
            sync_sel_frames: 0,
            scroll_followup_frame: false,
            last_scroll_px: 0,
            active_hl_color: fullfold_core::highlight::DEFAULT_HIGHLIGHT_COLOR.to_string(),
            active_hl_style: HighlightStyle::Highlight,
            sel_anchor_pos: None,
            pending_sel: None,
            active_hl_id: None,
            active_hl_pill_open: false,
            hovered_hl_id: None,
            peek_hl_id: None,
            hover_gen: 0,
            hover_wait: AnnotationHoverWait::Idle,
            margin_visible: false,
            margin_anchored_scroll: ScrollHandle::new(),
            margin_unanchored_scroll: ScrollHandle::new(),
            margin_scrolled_active_id: None,
            anno_sheet_scroll: ScrollHandle::new(),
            anno_sheet_scrolled_active_id: None,
            anno_drawer_anim: crate::motion::Tween::new(0.0),
            hl_note_cancel: false,
            typography_open: false,
            archive_confirm_open: false,
            display_markdown: None,
            indent_map: IndentMap::default(),
            view_mode: ReaderViewMode::Clean,
            annotations_open: false,
            bottom_folder_open: false,
            bottom_tags_expanded: false,
            tag_input: None,
            editing_hl: None,
            hl_history: HighlightHistory::default(),
            hl_sync_pending: false,
            image_overrides: HashMap::new(),
            image_dimensions: HashMap::new(),
            social_thumbs: HashMap::new(),
            image_width_drag: None,
            image_width_hint: None,
            image_hover_target: None,
            image_hover_corner: None,
            tv_extensions: None,
            ext_width: None,
            width_rebuild_gen: 0,
            toc: Vec::new(),
            toc_current: None,
            toc_hovered: false,
            toc_pinned: false,
            toc_dismissed: false,
            toc_anim: crate::motion::Tween::new(0.0),
            toc_close_gen: 0,
            toc_close_pending: false,
            toc_body_h: Rc::new(Cell::new(0.0)),
            toc_head_h: Rc::new(Cell::new(0.0)),
            toc_scroll: gpui_kit::ScrollHandle::new(),
            toc_scroll_anchor: None,
            anno_palette_id: None,
            pending_find: None,
            pending_highlight: None,
            pending_image_focus: None,
            focused_image_dest: None,
            image_focus_epoch: 0,
            find: ReaderFind::default(),
            last_scroll_top: None,
            image_adopt: crate::image_adopt::ImageAdoptState::default(),
            social_media_ix: 0,
            social_deck_expanded: false,
            template_state: TemplateViewState::default(),
        }
    }

    /// 清空全部临时标注交互态：切文章 / 切纯净↔快照前先 flush 草稿再调用，
    /// 彻底避免幽灵浮条、焦点残留与快捷键被旧编辑态吞掉。
    pub(crate) fn clear_annotation_transients(&mut self) {
        self.pending_sel = None;
        self.editing_hl = None;
        self.hl_note_cancel = false;
        self.active_hl_id = None;
        self.active_hl_pill_open = false;
        self.peek_hl_id = None;
        self.hovered_hl_id = None;
        self.hover_wait = AnnotationHoverWait::Idle;
        self.hover_gen = self.hover_gen.wrapping_add(1);
        self.anno_palette_id = None;
        self.image_width_drag = None;
        self.image_width_hint = None;
        self.image_hover_target = None;
        self.image_hover_corner = None;
        self.anno_drawer_anim.jump(0.0);
    }

    /// item 数据（高亮/标签等）写回的目标 ID：一律取正在展示的条目。
    ///
    /// 切条目过渡期 `id` 已指向新条目 B，而 `item` 仍是屏幕上正在展示的
    /// 旧条目 A；此时按 `id` 写回会把 A 上的改动错算到 B 头上。
    pub(crate) fn displayed_item_id(&self) -> Option<&ItemId> {
        self.item.as_ref().map(|i| &i.id)
    }
}

mod logic;
mod indent_map;
use logic::*;
pub(crate) mod translation_blocks;
mod translation_render;
pub(crate) mod translation;
pub(crate) mod selection_translate;
mod template;
pub(crate) use template::TemplateViewState;
mod find; use find::*;
pub(crate) mod image_focus;
pub(crate) use logic::{
    current_reader_font_family, is_reader_top_tip_key, preferred_reader_image, resolve_reader_font,
    should_hide_duplicate_title, strip_render_indent, visible_reader_tools, IndentMap,
    READER_FONT_PRESETS,
};

mod image_corners; pub(crate) use image_corners::*;
mod image_resize;
pub(crate) mod hidden_blocks;
mod reader_style; mod source_info;
mod reader_typography;
pub(crate) mod article_head;
pub(crate) mod head_block;
use image_resize::{ImageWidthDrag, ImageWidthHint};
pub(crate) use image_resize::CenteredImagePlugin;
#[cfg(test)]
pub(crate) use image_resize::{centered_image_data, image_caption, is_generic_image_alt};

/// 正文图片点击 → 单图灯箱：本地静态图、动图原件与演示版同源素材均交给灯箱；
/// 动图在灯箱内走有界播放（不再直接拒绝点击）。
pub(crate) fn reader_image_click_handler(
    weak: WeakEntity<AppView>,
    resolver: crate::reader_images::ReaderImageResolver,
) -> crate::reader_images::ImageClickFn {
    std::sync::Arc::new(move |dest: &str, _window: &mut Window, cx: &mut App| {
        let Some(path) = crate::reader_images::clickable_image_path(&resolver, dest) else {
            return;
        };
        let _ = weak.update(cx, |app, cx| {
            app.open_clean_image_preview(path, dest, cx)
        });
    })
}

/// 阅读分段「纯净 / 快照」与侧栏空间切换共用 `widgets::seg_slide_thumb`
/// （瓷片底 + 细描边 + 滑块阴影 + 百分比定位），材质只认 seg_thumb token。
mod display_cache; mod loading; mod layout; mod highlights;
pub(crate) use display_cache::{PreparedReaderDisplay, ReaderDisplayCache, ReaderDisplayKey};
pub(crate) mod header_layout;
mod toolbar; mod pane; mod snapshot; mod article;
pub(crate) mod social;
mod social_deck; mod x_post; mod toc; mod clip_images_bar; mod images_annotations; mod bottom;
pub(crate) mod annotations;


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
        parts.push(crate::i18n::tf("{} 分钟", &[("0", format!("{}", item.reading_min))]));
    }
    parts.join(" · ")
}

/// 正文抬头日期：`2026-12-15` / ISO 时间戳渲染为样例的「2026 年 12 月 15 日」。
pub(crate) fn format_published_date(raw: Option<&str>) -> Option<String> {
    let value = raw.map(str::trim).filter(|v| !v.is_empty())?;
    if let Some(date) = clip_source_date(Some(value)) {
        let mut parts = date.split('-');
        if let (Some(y), Some(m), Some(d), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
            && let (Ok(y), Ok(m), Ok(d)) = (y.parse::<u32>(), m.parse::<u32>(), d.parse::<u32>())
            && (1..=12).contains(&m)
            && (1..=31).contains(&d)
        {
            return Some(format!("{y} 年 {m} 月 {d} 日"));
        }
    }
    Some(value.to_string())
}

/// 视频时长（毫秒）→ 样例的「1 分 24 秒」；恰好整分钟用「N 分钟」。
pub(crate) fn format_duration_cn(ms: u64) -> Option<String> {
    if ms == 0 {
        return None;
    }
    let total = ms / 1000;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        Some(format!("{h} 小时 {m} 分 {s} 秒"))
    } else if m > 0 && s > 0 {
        Some(format!("{m} 分 {s} 秒"))
    } else if m > 0 {
        Some(format!("{m} 分钟"))
    } else {
        Some(format!("{s} 秒"))
    }
}

/// 批注输入框：仅 Enter（不含 Shift/修饰键）提交落盘；失焦只暂存为未提交草稿。
pub(crate) fn note_commits_on(event: &InputEvent) -> bool {
    matches!(
        event,
        InputEvent::PressEnter {
            secondary: false,
            shift: false
        }
    )
}

/// 批注输入框失焦时暂存草稿（不自动落盘）。
pub(crate) fn note_stashes_on(event: &InputEvent) -> bool {
    matches!(event, InputEvent::Blur)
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
    let targets = crate::reader_frames::collect_remote_image_targets(markdown);
    record_remote_image_targets(failed, &targets)
}

/// 把模板里的远程图片补记到失败列表，按原始地址去重，避免与正文失败或重复扫描累计。
pub(crate) fn record_remote_image_targets(failed: &mut Vec<String>, urls: &[String]) -> usize {
    let mut added = 0;
    for raw in urls {
        let url = raw.trim();
        if !(url.starts_with("http://") || url.starts_with("https://") || url.starts_with("//")) {
            continue;
        }
        if failed.iter().any(|seen| seen.trim() == url) {
            continue;
        }
        failed.push(url.to_string());
        added += 1;
    }
    added
}

#[cfg(test)]
#[path = "../../../tests/unit/ui_reader_pane_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/ui_reader_annotation_tests.rs"]
mod annotation_tests;

#[cfg(test)]
#[path = "../../../tests/unit/ui_reader_media_layout_tests.rs"]
mod media_layout_tests;

#[cfg(test)]
#[path = "../../../tests/unit/ui_reader_translation_tests.rs"]
mod translation_tests;
