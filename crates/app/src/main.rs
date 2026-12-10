#![recursion_limit = "2048"]

//! Fullfold（tuxia）桌面界面。
//!
//! 架构：所有 backend 调用走 `bg` 后台线程，UI 只收发消息；
//! 全出血 Resurf 风格三栏布局 + 跨平台原生适配 + 完整拖拽归类/右键菜单/快捷键/高清预览闭环。

mod api;
mod bg;
mod boot_perf;
mod clipboard;
#[cfg(feature = "devtools")]
mod devtools;
mod edition;
mod fake;
mod hover_intent;
mod hotkey;
mod image_cache;
mod inspector_pref;
mod logging;
mod math;
mod motion;
mod native_glass;
mod overlay_pos;
mod palette;
mod quiet_cli;
mod quicklook_blur;
mod quicklook_glass;
mod reader_frames;
mod settings;
mod snapshot_webview;
mod update;
mod ui;
#[cfg(target_os = "macos")]
mod video_player;
mod video_webview;
mod whats_new;
mod window_state;

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Local;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::scroll::ScrollbarHandle;
use gpui_kit::component::{h_flex, Theme, ThemeMode, VirtualListScrollHandle};
use gpui_kit::*;

use api::*;
use ui::card_exit::CardExitTracker;
use ui::skeleton::DelayedLoading;
use bg::{Bg, Job, Msg};
use motion::*;
use palette::Palette;
use palette::alpha_mul;
use ui::widgets::icon_el;
use settings::Settings;

pub(crate) const SIDEBAR_W: f32 = 224.0;
pub(crate) const SIDEBAR_MIN_W: f32 = 180.0;
pub(crate) const SIDEBAR_MAX_W: f32 = 360.0;
/// 剪藏三栏模式中栏默认宽度与可拖动范围
pub(crate) const CLIP_FEED_W: f32 = 336.0;
pub(crate) const CLIP_FEED_MIN_W: f32 = 240.0;
pub(crate) const CLIP_FEED_MAX_W: f32 = 520.0;
pub(crate) const CLIP_PAD_X: f32 = 8.0;
pub(crate) const CLIP_CARD_GAP: f32 = 10.0;
/// 剪藏卡片右侧留 1px 抗锯齿余量，选中态 1px 描边不被滚动容器裁掉。
pub(crate) const CLIP_CARD_EDGE_GUTTER: f32 = 1.0;
/// macOS 红绿灯右侧水平安全区（x=16 起点 + 52px 宽度 + 16px 对称留白）
pub(crate) const MAC_TRAFFIC_LIGHT_SAFE_W: f32 = 84.0;
pub(crate) const INSPECTOR_W: f32 = 308.0;
/// Windows/Linux 自绘窗口控制区预留宽度（3 × 36px + 分组线与留白）。
pub(crate) const WINDOW_CONTROLS_W: f32 = 124.0;
pub(crate) const MASONRY_BAND: f32 = 800.0;
pub(crate) const GRID_GAP: f32 = 12.0;
pub(crate) const GRID_PAD_X: f32 = 16.0;
pub(crate) const TOP_SAFE_H: f32 = 56.0;
pub(crate) const TOP_BANNER_EXTRA_H: f32 = 42.0;
pub(crate) const BOTTOM_SAFE_H: f32 = 72.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaneDragKind {
    Sidebar,
    ClipFeed,
}

#[derive(Clone, Copy)]
pub(crate) struct PaneDrag {
    pub kind: PaneDragKind,
    pub start_x: f32,
    pub start_w: f32,
}

// ---------- 基础枚举 ----------

/// 顶层工作空间：彻底分离「网页剪藏（三栏阅读）」与「图库（瀑布流素材库）」。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppSpace {
    Clips,
    Gallery,
}

impl AppSpace {
    pub fn as_str(self) -> &'static str {
        match self {
            AppSpace::Clips => "clips",
            AppSpace::Gallery => "gallery",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s {
            "gallery" => AppSpace::Gallery,
            _ => AppSpace::Clips,
        }
    }
    pub fn scope(self) -> ScopeFilter {
        match self {
            AppSpace::Clips => ScopeFilter::Clips,
            AppSpace::Gallery => ScopeFilter::Gallery,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViewMode {
    Waterfall,
    Rows,
    List,
}

impl ViewMode {
    fn as_str(self) -> &'static str {
        match self {
            ViewMode::Waterfall => "waterfall",
            ViewMode::Rows => "rows",
            ViewMode::List => "list",
        }
    }
    fn from_str(s: &str) -> Self {
        match s {
            "rows" => ViewMode::Rows,
            "list" => ViewMode::List,
            _ => ViewMode::Waterfall,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum NavSel {
    All,
    Unread,
    Inbox,
    Archived,
    Favorites,
    Highlighted,
    Uncategorized,
    Untagged,
    Tag(String),
    Folder(String),
    Trash,
}

impl NavSel {
    /// 解析旧版配置可能保存的导航名（大小写不敏感）。
    ///
    /// 「未分类 / 未标签」已从独立导航并入「全部」的筛选，旧值统一回退到
    /// `All`，并告诉调用方要自动勾选哪个筛选位，绝不因旧配置崩溃或丢数据。
    pub(crate) fn from_saved_label(raw: &str) -> Option<(NavSel, bool, bool)> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "all" | "全部" => Some((NavSel::All, false, false)),
            "unread" | "未读" => Some((NavSel::Unread, false, false)),
            "inbox" | "收件箱" => Some((NavSel::Inbox, false, false)),
            "archived" | "archive" | "归档" => Some((NavSel::Archived, false, false)),
            "favorites" | "starred" | "星标" => Some((NavSel::Favorites, false, false)),
            "highlighted" | "标注" => Some((NavSel::Highlighted, false, false)),
            "unfiled" | "uncategorized" | "未分类" => Some((NavSel::All, true, false)),
            "untagged" | "未标签" | "未打标签" => Some((NavSel::All, false, true)),
            "trash" | "回收站" => Some((NavSel::Trash, false, false)),
            _ => None,
        }
    }

    /// 旧版侧栏把「未分类 / 未标签」当独立导航；升级后它们已并入「全部」筛选。
    /// 任何来源（旧配置、旧历史快照）读到旧导航都在这里安全回退。
    pub(crate) fn normalize_legacy(self) -> (NavSel, bool, bool) {
        match self {
            NavSel::Uncategorized => {
                NavSel::from_saved_label("unfiled").unwrap_or((NavSel::All, true, false))
            }
            NavSel::Untagged => {
                NavSel::from_saved_label("untagged").unwrap_or((NavSel::All, false, true))
            }
            other => (other, false, false),
        }
    }
}

/// 瀑布流卡片位置：逐张放最矮列。
#[derive(Clone, Copy)]
pub struct CardPos {
    pub ix: usize,
    pub x: f32,
    pub y: f32,
    pub h: f32,
}

/// 历史快照：导航 + 搜索 + 筛选 + 排序，供 ←→ 回退/前进（≤50 步）。
#[derive(Clone)]
pub struct NavSnap {
    nav: NavSel,
    text: String,
    sort: Sort,
    colors: Vec<String>,
    exts: Vec<String>,
    tags: Vec<String>,
    /// 「全部」视图的整理状态筛选，也要能随前进后退恢复。
    uncategorized: bool,
    untagged: bool,
    /// 图库内容类型筛选（全部/图片/视频），也要能随前进后退恢复。
    media: Option<ItemKind>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThemePref {
    Light,
    Dark,
    System,
}

impl ThemePref {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ThemePref::Light => "light",
            ThemePref::Dark => "dark",
            ThemePref::System => "system",
        }
    }
    fn from_str(s: &str) -> Self {
        match s {
            "dark" => ThemePref::Dark,
            "system" => ThemePref::System,
            _ => ThemePref::Light,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PopupKind {
    Filter,
    ImportMenu,
    /// 阅读区顶栏「··· 更多」：离线快照、复制 Markdown/HTML、查看详情。
    ReaderMore,
    /// 阅读区通用「分享 / 导出」多目标菜单。
    ReaderShare,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditField {
    Title,
    Note,
    Tag,
    SourceUrl,
}

// ---------- 拖拽载荷与幽灵视图 ----------

/// 库内素材拖拽载荷：单选或多选整组拖到侧栏文件夹 / 标签 / 收藏 / 回收站。
#[derive(Clone)]
pub(crate) struct DragItems {
    pub ids: Vec<ItemId>,
    pub label: String,
}

/// 侧栏文件夹拖拽载荷：调整父子层级。
#[derive(Clone)]
pub(crate) struct DragFolder {
    pub id: FolderId,
    pub name: String,
}

pub(crate) struct DragGhost {
    pub label: String,
    pub icon: IconName,
    pub accent: Hsla,
}

impl Render for DragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .h(px(30.))
            .px(px(12.))
            .gap(px(6.))
            .rounded(px(15.))
            .bg(self.accent)
            .text_color(white())
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.22),
                offset: point(px(0.), px(6.)),
                blur_radius: px(18.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(ui::widgets::icon_el(self.icon, 13., white()))
            .child(self.label.clone())
    }
}

/// 素材拖拽幽灵：缩略图本体（替代旧文字药丸）。
/// gpui-pre 把预览左上角锚定在 `鼠标 - 按压点偏移`，即等价于被拖元素的原始位置；
/// 因此幽灵按「原缩略图盒 × 0.9」绘制、以 pad 内缩居中覆盖原缩略图，
/// 按压点在图内的相对位置全程不变，起拖无跳变、移动跟手。
pub(crate) struct DragThumbGhost {
    /// 可见幽灵尺寸（原盒 × 0.9）
    pub w: f32,
    pub h: f32,
    /// 补偿位移：让幽灵居中覆盖原缩略图在原元素盒中的位置
    pub pad_x: f32,
    pub pad_y: f32,
    pub radius: f32,
    pub thumb: Option<PathBuf>,
    pub bg: Hsla,
    pub border: Hsla,
    pub badge: Hsla,
    pub count: usize,
    /// 缩略图走有界缓存，拖拽时也不碰全局无界资产缓存。
    pub image_cache: Entity<image_cache::BudgetedImageCache>,
}

impl Render for DragThumbGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut box_el = div()
            .relative()
            .w(px(self.w))
            .h(px(self.h))
            .rounded(px(self.radius));
        // 只有没有缩略图时才铺占位底色；图片自己铺满时再垫直角底色会从圆角渗出。
        if self.thumb.is_none() {
            box_el = box_el.bg(self.bg);
        }
        box_el = box_el
            .border_1()
            .border_color(self.border)
            .overflow_hidden()
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.30),
                offset: point(px(0.), px(10.)),
                blur_radius: px(28.),
                spread_radius: px(0.),
                inset: false,
            }])
            .children(
                self.thumb.as_ref().map(|p| {
                    img(p.as_path())
                        .size_full()
                        .rounded(px(crate::palette::inner_border_radius(self.radius, 1.0)))
                        .object_fit(ObjectFit::Cover)
                        .image_cache(&self.image_cache)
                }),
            );
        if self.count > 1 {
            box_el = box_el.child(
                div()
                    .absolute()
                    .bottom(px(7.))
                    .right(px(7.))
                    .h(px(18.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .bg(self.badge)
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(hsla(0., 0., 1., 0.92))
                            .child(self.count.to_string()),
                    ),
            );
        }
        div().pl(px(self.pad_x)).pt(px(self.pad_y)).child(box_el)
    }
}

// ---------- 右键上下文菜单 & 弹窗 ----------

#[derive(Clone)]
pub(crate) enum ContextMenuKind {
    Item(ItemId),
    Folder { id: FolderId, name: String },
    Tag(String),
    TrashNav,
}

#[derive(Clone)]
pub(crate) struct ContextMenu {
    pub kind: ContextMenuKind,
    pub pos: Point<Pixels>,
}

#[derive(Clone)]
pub(crate) enum DialogKind {
    NewFolder {
        parent: Option<FolderId>,
        parent_name: Option<String>,
    },
    NewTag,
    ConfirmDeleteTag {
        name: String,
    },
    RenameFolder {
        id: FolderId,
        old_name: String,
    },
    ConfirmDeleteFolder {
        id: FolderId,
        name: String,
    },
    ConfirmEmptyTrash,
    ConfirmPurge(Vec<ItemId>),
}

pub(crate) struct DialogState {
    pub kind: DialogKind,
    pub input: Option<Entity<InputState>>,
    pub _sub: Option<Subscription>,
    /// 观察 InputState 实体本身：逐键、IME、程序化 set_value 都会通知，
    /// 用于实时刷新清空按钮、禁用态与内联报错。
    pub _observe: Option<Subscription>,
    pub input_focused: bool,
    /// IME 组合态下按下的 Esc/Enter 已由 InputState 消费；键事件层只清标记，
    /// 不再关窗或提交，避免选词时误关弹窗/误建文件夹。
    pub ime_key_consumed: Rc<Cell<bool>>,
    pub anim: Spring,
    pub closing: bool,
}

pub(crate) struct UndoTrash {
    pub ids: Vec<ItemId>,
}

/// 可撤销的批量状态变更：记录每项改动前的状态，撤销时逐组回滚。
pub(crate) struct UndoStatus {
    pub entries: Vec<(ItemId, ItemStatus)>,
}

// ---------- 子状态 ----------

pub(crate) enum EditInput {
    Single(Entity<InputState>),
    Multi(Entity<TextareaState>),
}

pub(crate) struct Editing {
    pub field: EditField,
    pub input: EditInput,
    pub _sub: Subscription,
}

/// 预览层级：空格快看 / 内嵌详情 / 文章内嵌视频独立全屏。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreviewMode {
    QuickLook,
    Detail,
    StandaloneVideo,
}

/// 预览原图的加载态：真实文件缺失时给兜底卡，示范库直接给色卡，绝不无限等待。
#[derive(Clone, Debug)]
pub(crate) enum PreviewAssetState {
    Ready(PathBuf),
    Loading,
    Missing(String),
    Placeholder,
}

pub(crate) struct PreviewState {
    pub mode: PreviewMode,
    pub index: usize,
    /// 当前预览条目的稳定 ID；列表刷新后按 ID 找回新下标。
    pub item_id: Option<ItemId>,
    pub zoom: f32,
    pub pan: Point<Pixels>,
    pub drag: Option<Point<Pixels>>,
    pub dragged: bool,
    /// Ctrl/Cmd+0 的「实际大小」状态；false = 适应窗口。
    pub actual: bool,
    pub anim: Tween,
    pub closing: bool,
    /// 视频预览的播放状态；图片为 `None`。
    pub video: Option<VideoPreview>,
}

/// 软件内视频预览：默认静音、与 WebView2（Windows）/ AVPlayer（macOS）同步。
pub(crate) struct VideoPreview {
    /// 本地视频文件；刚打开时可能尚未从后台取回。
    pub path: Option<PathBuf>,
    pub title: String,
    pub duration_ms: u64,
    pub playing: bool,
    pub muted: bool,
    pub position: f64,
    pub duration: f64,
    /// 解码失败 / 缺少 WebView2 时的兜底文案。
    pub error: Option<String>,
    /// 文章内嵌视频（Standalone）没有条目 ID。
    pub standalone: bool,
    /// 对应的图库条目：路径回填按 ID 匹配，删除后索引前移也不会认错。
    pub id: Option<ItemId>,
    /// 已探测的文件挂载（路径 + 总字节数），供自定义协议分段读取。
    pub mount: Option<std::sync::Arc<video_webview::VideoMount>>,
}

/// 文章内嵌视频（无条目）在预览里只能看：翻页/删除/复制一律拦下，
/// 否则会把 `index = 0` 当成图库首条误操作。GPUI 与 WebView 转发两条路共用。
fn standalone_blocks_key(standalone: bool, key: &str, cmd: bool) -> bool {
    if !standalone {
        return false;
    }
    matches!(key, "left" | "right" | "delete" | "backspace") || (cmd && key == "c")
}

/// WebView 播放页转发的是 `KeyboardEvent.code`（`ArrowLeft`/`KeyF`），
/// 归一化成 GPUI 的键名，让两条入口共用同一套拦截与分发。
fn normalize_player_key(key: &str) -> String {
    match key {
        "ArrowLeft" => "left".to_string(),
        "ArrowRight" => "right".to_string(),
        "KeyF" => "f".to_string(),
        other => other.to_ascii_lowercase(),
    }
}

/// 删除预览中的第 `removed` 项后，预览应停在哪一项（返回删除后的下标；`None` = 无可看项）。
///
/// 优先顺延到下一条可预览素材（列表整体前移一位），没有则回退上一条。
/// `previewable` 与 `items` 等长：只有图片 / 视频参与全屏预览。
fn preview_target_after_removal(removed: usize, previewable: &[bool]) -> Option<usize> {
    if removed >= previewable.len() {
        return None;
    }
    if let Some(next) = (removed + 1..previewable.len()).find(|i| previewable[*i]) {
        return Some(next - 1);
    }
    (0..removed).rev().find(|i| previewable[*i])
}

/// 原图请求闸门：已缓存/正在取/已失败都不再发后台任务。
fn original_needs_request(cached: bool, pending: bool, failed: bool) -> bool {
    !cached && !pending && !failed
}

/// 列表刷新后找回预览项：优先按稳定 ID；原项被移除时按删除顺延规则落到相邻可预览项。
fn preview_index_after_refresh(
    old_index: usize,
    old_id: Option<&str>,
    old_previewable: &[bool],
    new_ids: &[ItemId],
    new_previewable: &[bool],
) -> Option<usize> {
    if let Some(id) = old_id {
        if let Some(ix) = new_ids.iter().position(|new_id| new_id == id) {
            return Some(ix);
        }
    } else if old_index < new_ids.len() && new_previewable.get(old_index).copied().unwrap_or(false) {
        return Some(old_index);
    }
    let target = preview_target_after_removal(old_index, old_previewable)?;
    if target >= new_ids.len() {
        return None;
    }
    if new_previewable.get(target).copied().unwrap_or(false) {
        return Some(target);
    }
    (target..new_ids.len())
        .find(|ix| new_previewable.get(*ix).copied().unwrap_or(false))
        .or_else(|| {
            (0..target)
                .rev()
                .find(|ix| new_previewable.get(*ix).copied().unwrap_or(false))
        })
}

impl VideoPreview {
    fn new(title: String, duration_ms: u64, muted: bool, standalone: bool) -> Self {
        Self {
            path: None,
            title,
            duration_ms,
            playing: true,
            muted,
            position: 0.0,
            duration: duration_ms as f64 / 1000.0,
            error: None,
            standalone,
            id: None,
            mount: None,
        }
    }
}

/// 阅读页叠层状态：文章元数据 + 正文加载。
pub(crate) struct ReaderState {
    pub id: ItemId,
    pub title: String,
    pub author: Option<String>,
    pub published_at: Option<String>,
    pub source_url: Option<String>,
    pub reading_min: u32,
    /// 条目目录（正文图片相对此目录解析）。
    pub dir: Option<PathBuf>,
    pub cover: Option<PathBuf>,
    pub markdown: Option<String>,
    pub error: Option<String>,
    pub anim: Tween,
    pub closing: bool,
}

/// 文章卡用的轻量元数据缓存条目。
#[derive(Clone)]
pub(crate) struct ArticleMeta {
    pub author: Option<String>,
    pub published_at: Option<String>,
    pub reading_min: u32,
    pub source_url: Option<String>,
    pub cover: Option<PathBuf>,
    pub dir: Option<PathBuf>,
}

pub(crate) struct ImportAnim {
    pub progress: f32,
    pub target: f32,
}

pub(crate) struct Welcome {
    pub anim: Spring,
    pub closing: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub can_cancel: bool,
}

#[derive(Default)]
pub(crate) struct ThumbCache {
    entries: HashMap<(ItemId, u32), PathBuf>,
    order: HashMap<u32, VecDeque<ItemId>>,
    pending: HashSet<(ItemId, u32)>,
    failed: HashSet<(ItemId, u32)>,
}

const THUMB_CAP_512: usize = 1000;
const THUMB_CAP_1024: usize = 48;

/// 动图格式：GPUI 会把全部帧一次性解码，列表与灯箱一律改用静态首帧缩略图。
pub(crate) fn is_animated_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "gif" | "webp" | "apng" | "avif"
    )
}

impl ThumbCache {
    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.pending.clear();
        self.failed.clear();
    }

    fn get(&mut self, id: &str, px: u32) -> Option<PathBuf> {
        let key = (id.to_string(), px);
        let path = self.entries.get(&key).cloned()?;
        if let Some(q) = self.order.get_mut(&px) {
            if let Some(pos) = q.iter().position(|x| x == id) {
                q.remove(pos);
            }
            q.push_back(id.to_string());
        }
        Some(path)
    }

    fn insert(&mut self, id: String, px: u32, path: PathBuf) {
        let key = (id.clone(), px);
        self.entries.insert(key, path);
        self.pending.remove(&(id.clone(), px));
        let q = self.order.entry(px).or_default();
        q.push_back(id.clone());
        let cap = if px >= 1024 {
            THUMB_CAP_1024
        } else {
            THUMB_CAP_512
        };
        while q.len() > cap {
            if let Some(old) = q.pop_front() {
                self.entries.remove(&(old, px));
            }
        }
    }

    fn mark_failed(&mut self, id: &str, px: u32) {
        self.pending.remove(&(id.to_string(), px));
        self.failed.insert((id.to_string(), px));
    }

    fn failed(&self, id: &str, px: u32) -> bool {
        self.failed.contains(&(id.to_string(), px))
    }
}

// ---------- 应用主状态 ----------

pub(crate) struct AppView {
    pub palette: Palette,
    pub theme_pref: ThemePref,

    pub bg: Bg,
    pub is_fake: bool,
    /// 仅 `FULLFOLD_FAKE=1` 的 FakeBackend；`FULLFOLD_DEMO_LIB` 打开真实库时仍为 false。
    pub fake_backend: bool,
    /// 自动化宣发场景（由 `FULLFOLD_SHOWCASE_SCENE` 指定），触发一次后清空。
    pub showcase_scene: Option<String>,
    pub lib: Option<LibraryInfo>,
    pub welcome: Option<Welcome>,
    pub thumbs: ThumbCache,
    /// 图库/预览共用的有界图片缓存（按字节 LRU，淘汰时释放纹理）。
    pub image_cache: Entity<image_cache::BudgetedImageCache>,
    /// 灯箱关闭/切图后待释放的图片资源，统一在 `tick_animations` 里用 window 释放。
    pub pending_image_releases: Vec<PathBuf>,
    /// QuickLook 定格背景纹理：替换/清空时先入队，tick 中用 window 统一 drop。
    pub pending_backdrop_releases: Vec<Arc<gpui_kit::RenderImage>>,
    pub orig_cache: HashMap<ItemId, PathBuf>,
    pub orig_pending: HashSet<ItemId>,
    /// 原图取回失败的条目与原因；命中后不再每帧重发后台任务。
    pub orig_failed: HashMap<ItemId, String>,

    pub space: AppSpace,
    pub clip_kind_filter: Option<ItemKind>,
    /// 图库「全部 / 图片 / 视频」筛选；`None` = 全部。
    pub media_kind_filter: Option<ItemKind>,
    pub clip_focus_mode: bool,
    pub clip_reader: Option<ui::reader_pane::ClipReaderState>,
    /// 阅读区「网页快照」的原生内嵌 WebView 宿主（懒创建，空闲 30s 释放）。
    pub snapshot_webview: snapshot_webview::SnapshotHost,
    /// Windows 内嵌视频播放器宿主（懒创建 + 遮挡矩阵 + 空闲回收）。
    pub video_webview: video_webview::VideoHost,
    pub video_events_tx: async_channel::Sender<(u64, video_webview::VideoEvent)>,
    pub video_events_rx: async_channel::Receiver<(u64, video_webview::VideoEvent)>,
    /// 视频画面区域（逻辑像素 + scale），由预览渲染时回填。
    pub video_viewport: Rc<Cell<(f32, f32, f32, f32, f32)>>,
    /// macOS 原生 AVPlayer（默认静音，画面经 GPUI surface 绘制）。
    #[cfg(target_os = "macos")]
    pub mac_video: Option<crate::video_player::VideoPlayer>,
    pub quiet_dialog: Option<ui::quiet_modal::QuietExportDialog>,

    pub nav: NavSel,
    pub sort: Sort,
    pub view_mode: ViewMode,
    pub tile_scale: f32,
    pub popup: Option<PopupKind>,
    pub popup_anchor_left: bool,
    pub popup_anim: Tween,
    pub context_menu: Option<ContextMenu>,

    pub search: Entity<InputState>,
    pub search_focused: bool,
    pub search_text: String,
    pub search_open: bool,
    pub search_dirty_at: Option<Instant>,
    pub filter_colors: Vec<String>,
    pub filter_exts: Vec<String>,
    pub filter_tags: Vec<String>,
    /// 「全部」视图的整理状态筛选：只看不属于任何文件夹的条目。
    pub filter_uncategorized: bool,
    /// 「全部」视图的整理状态筛选：只看没有任何标签的条目。
    pub filter_untagged: bool,
    pub hist: Vec<NavSnap>,
    pub hist_ix: usize,
    /// 打开库后的首屏落点待定（计数回来后决定 收件箱 / 全部）。
    pub landing_pending: bool,
    pub tags_expanded: bool,
    pub collapsed_folders: HashSet<FolderId>,

    pub items: Rc<Vec<ItemSummary>>,
    pub rows: Rc<Vec<Size<Pixels>>>,
    pub total: usize,
    pub counts: Counts,
    pub tags: Vec<TagCount>,
    pub folders: Vec<Folder>,

    pub selection: Vec<ItemId>,
    pub anchor_ix: Option<usize>,
    pub sel_item: Option<(ItemId, Item, Option<Exif>)>,
    pub sel_items: Vec<Item>,
    /// 图库卡片当前悬停下标；空格无选中时用它回退。
    pub hovered_gallery_item: Option<usize>,
    /// 本次空格按下打开快看的时刻；松手 >=300ms 关闭，短按清标记并保留。
    pub space_hold_opened_at: Option<Instant>,

    pub list_handle: VirtualListScrollHandle,
    pub sidebar_w: f32,
    pub clip_feed_w: f32,
    pub pane_drag: Option<PaneDrag>,
    pub sidebar_spring: Spring,
    pub inspector_spring: Spring,
    pub sidebar_collapsed: bool,
    /// 检查器状态机：图库记住偏好，剪藏只做临时悬浮。
    pub inspector_state: inspector_pref::InspectorState,

    pub layout_sig: (u8, usize, usize, u32, bool),
    pub mason: Rc<Vec<CardPos>>,
    pub mason_bands: Rc<Vec<Vec<CardPos>>>,
    pub mason_h: f32,
    pub cols: usize,
    pub tile_w: f32,
    pub avail_w: f32,
    pub content_w: f32,
    pub reset_scroll_pending: bool,

    pub last_frame: Instant,
    pub hover: HashMap<String, (f32, f32)>,
    pub thumb_fade: HashMap<ItemId, f32>,
    pub thumb_faded: HashSet<ItemId>,
    pub roll_total: RollingNumber,
    pub view_fade: Tween,
    /// 017 防闪烁加载状态机（300ms 延时 / 500ms 最短展示）。
    pub loading: DelayedLoading,
    /// 014 卡片离场状态机（最多 3 张标准动画，超出快速淡出）。
    pub card_exit: CardExitTracker,
    /// 离场期间延后本地列表刷新，保证动画能看完；数据本身已立即提交。
    /// (到期时间, 是否清选区, 挂起时的视图代际)
    pub deferred_query: Option<(Instant, bool, u64)>,
    /// 视图上下文代际：切换空间/导航/筛选/搜索时递增，丢弃上一视图的迟到刷新。
    pub view_gen: u64,
    /// 最近一次列表查询失败原因（驱动空状态里的“重新加载”）。
    pub load_error: Option<String>,

    pub dialog: Option<DialogState>,
    pub overlay: Option<PreviewState>,
    /// QuickLook 打开瞬间冻结的软件画面（Windows 真实抓帧；其它平台为 None）。
    pub quicklook_backdrop: Option<quicklook_blur::Backdrop>,
    pub reader: Option<ReaderState>,
    /// 本地桥句柄；打开库后启动，换库/退出时 drop 停止。
    pub bridge: Option<fullfold_bridge::BridgeHandle>,
    /// 桥启动失败原因（端口全占用等），显示在「设置 → 浏览器扩展」里。
    pub bridge_error: Option<String>,
    /// 统一「设置」弹窗当前页签；`None` 表示关闭。
    pub settings_tab: Option<ui::settings_modal::SettingsTab>,
    /// 「?」键盘快捷键速查浮层是否打开。
    pub shortcuts_open: bool,
    /// 速查浮层的搜索词（实时过滤）。
    pub shortcut_query: String,
    /// 速查浮层搜索输入框。
    pub shortcut_search: Entity<InputState>,
    /// 上次落盘的窗口矩形；`bounds_pending` 是最近一次观察到、等待 2s 防抖写盘的矩形。
    /// 只记录「窗口态 + 可见」的窗口：最小化（Windows 会报 -32000）与最大化/全屏不覆盖。
    pub bounds_saved: Option<window_state::SavedBounds>,
    pub bounds_pending: Option<window_state::SavedBounds>,
    /// 是否已有一个 2s 防抖任务在等待（避免拖拽时为每次移动都起一个任务）。
    pub bounds_debounce_active: bool,
    /// 「设置 → 浏览器扩展」里配对卡的「已连接」缓存与上次检查时间。
    pub pair_connected: bool,
    pub pair_conn_at: Option<Instant>,
    /// 桥的 StatusProvider 共享快照（库 ID + 收件箱数）。
    pub bridge_status: std::sync::Arc<std::sync::Mutex<fullfold_bridge::BridgeStatus>>,
    /// 文章卡元数据缓存；`None` 表示加载失败（不再重试）。
    pub article_meta: HashMap<ItemId, Option<ArticleMeta>>,
    pub article_meta_pending: HashSet<ItemId>,
    pub undo_trash: Option<UndoTrash>,
    pub undo_status: Option<UndoStatus>,
    /// 纯图标顶栏的悬停意图状态机（500ms 首次等待 / 0ms 相邻切换 / 400ms 宽限）。
    pub hover_intent: hover_intent::HoverIntent,
    /// 桌面端两级提示：顶部 Toast + 右上角持久通知卡。
    pub notices: ui::notifications::NoticeCenter,
    pub tag_picker_open: bool,
    pub folder_picker_open: bool,
    pub editing: Option<Editing>,
    pub import: Option<ImportAnim>,
    pub import_hint: Option<(String, Instant)>,
    pub exif_open: bool,
    pub clipboard_hint: Option<(String, Instant)>,
    /// 外部文件拖入的路径数（0 = 无拖放高亮）
    pub drag_count: usize,
    /// 全局捕获热键注册结果（false = 被占用，已提示）。
    pub capture_hotkey_ok: bool,
    /// 当前导入是否来自全局捕获（决定完成 toast 文案）。
    pub capture_import_pending: bool,

    pub query_gen: u64,
    pub query_clear_on_apply: bool,
    pub pending_deleted_folder: Option<FolderId>,

    pub grid_focus: FocusHandle,
    /// 确认类弹窗没有输入框，需要把焦点放到弹窗壳上，Esc/Enter 才能稳定到达。
    pub dialog_focus: FocusHandle,
    focused_once: bool,

    pub perf_on: bool,
    pub frame_dts: VecDeque<Duration>,
    pub frames_since_report: usize,

    /// 软件更新状态（检查 / 发现新版 / 下载校验 / 就绪）。
    pub update_state: update::State,
    /// 本次会话是否手动收起了更新提示胶囊。
    pub update_pill_dismissed: bool,
    /// 侧栏底部「新版本亮点」卡片是否可见（一次性、不持久化）。
    pub whats_new_open: bool,
    /// 更新卡内部滚动位置：用于按真实溢出/触底动态显示底部渐隐。
    pub whats_new_scroll: ScrollHandle,
    /// 更新卡是否已完成首帧高度测量（测量后补一帧，决定初始渐隐）。
    pub whats_new_measured: bool,
    /// 「连接」页 Quiet.md 目标卡片是否展开配置。
    pub conn_quiet_open: bool,
    /// 连接页探测缓存：Quiet CLI 与自带 fullfold-cli（避免每帧扫 PATH）。
    pub quiet_bin_cache: Option<Option<PathBuf>>,
    pub cli_bin_cache: Option<Option<PathBuf>>,

    subscriptions: Vec<Subscription>,
    pub settings: Settings,
    pub viewport_w: f32,
    pub viewport_h: f32,
    /// macOS 原生 `NSGlassEffectView` 液态玻璃侧栏句柄。
    native_glass: native_glass::NativeSidebarGlass,
    /// macOS 空格快看原生虚化背板。
    quicklook_glass: quicklook_glass::NativeQuicklookBlur,
    boot: Instant,
    ready_logged: bool,
}

impl AppView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let video_events = async_channel::unbounded::<(u64, video_webview::VideoEvent)>();
        let bg = Bg::start();
        let settings = settings::load();
        // 「透明玻璃效果」用户开关：在主题/首帧之前生效，palette 的玻璃函数统一读取它。
        crate::palette::set_translucent_glass(settings.translucent_glass);
        let fake = std::env::var("FULLFOLD_FAKE").ok().as_deref() == Some("1");
        let demo_lib = std::env::var("FULLFOLD_DEMO_LIB")
            .ok()
            .filter(|v| !v.trim().is_empty());
        let showcase_scene = std::env::var("FULLFOLD_SHOWCASE_SCENE")
            .ok()
            .filter(|v| !v.trim().is_empty());
        let is_demo = fake || demo_lib.is_some();
        #[cfg(feature = "devtools")]
        let dev_theme = devtools::startup_theme();
        #[cfg(not(feature = "devtools"))]
        let dev_theme: Option<ThemePref> = None;
        let theme_pref = dev_theme
            .or_else(|| {
                std::env::var("FULLFOLD_THEME")
                    .ok()
                    .map(|t| ThemePref::from_str(&t))
            })
            .unwrap_or_else(|| ThemePref::from_str(&settings.theme));
        apply_theme(theme_pref, cx);
        let palette = resolve_palette(theme_pref, cx);
        #[cfg(feature = "devtools")]
        let dev_space = devtools::startup_space();
        #[cfg(not(feature = "devtools"))]
        let dev_space: Option<AppSpace> = None;
        let space = dev_space.unwrap_or_else(|| match showcase_scene.as_deref() {
            Some("gallery") => AppSpace::Gallery,
            Some("clips" | "settings") => AppSpace::Clips,
            _ => AppSpace::from_str(&settings.space),
        });
        let inspector_state =
            inspector_pref::InspectorState::for_space(settings.gallery_inspector_open, space);
        let view_mode = ViewMode::from_str(&settings.view_mode);
        let tile_scale = if showcase_scene.is_some() {
            230.0
        } else {
            (settings.tile_scale as f32).clamp(140.0, 360.0)
        };
        let sidebar_w = if showcase_scene.is_some() {
            SIDEBAR_W
        } else {
            (settings.sidebar_width as f32).clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W)
        };
        let clip_feed_w = if showcase_scene.is_some() {
            326.0
        } else {
            (settings.clip_feed_width as f32).clamp(CLIP_FEED_MIN_W, CLIP_FEED_MAX_W)
        };

        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索标题、备注、标签、文件名…"));
        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(&search, window, {
            let search = search.clone();
            move |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let next = search.read(cx).value().to_string();
                    if next != this.search_text {
                        this.search_text = next;
                        this.search_dirty_at = Some(Instant::now());
                        this.request_query(true);
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => {
                    if this.search_dirty_at.take().is_some() {
                        this.hist_push();
                    }
                    this.dismiss_search_bar(window, cx);
                }
                InputEvent::Focus => this.search_focused = true,
                InputEvent::Blur => this.search_focused = false,
            }
        }));

        let shortcut_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("搜索操作或按键…")
        });
        // 速查卡搜索用「观察输入实体」而不是 Change 事件：部分输入路径（逐键、IME、
        // 程序化 set_value）不会派发 Change，但每次文本变化都会通知实体本身。
        subs.push(cx.observe(&shortcut_search, |this, input, cx| {
            let next = input.read(cx).value().to_string();
            if next != this.shortcut_query {
                this.shortcut_query = next;
                cx.notify();
            }
        }));

        let mut app = Self {
            palette,
            theme_pref,
            bg,
            is_fake: is_demo,
            fake_backend: fake,
            showcase_scene: showcase_scene.clone(),
            lib: None,
            welcome: None,
            thumbs: ThumbCache::default(),
            image_cache: cx.new(|_| {
                image_cache::BudgetedImageCache::new(image_cache::IMAGE_BUDGET_BYTES)
            }),
            pending_image_releases: Vec::new(),
            pending_backdrop_releases: Vec::new(),
            orig_cache: HashMap::new(),
            orig_pending: HashSet::new(),
            orig_failed: HashMap::new(),
            space,
            clip_kind_filter: None,
            media_kind_filter: None,
            clip_focus_mode: false,
            clip_reader: None,
            snapshot_webview: snapshot_webview::SnapshotHost::new(),
            video_webview: video_webview::VideoHost::default(),
            video_events_tx: video_events.0,
            video_events_rx: video_events.1,
            video_viewport: Rc::new(Cell::new((0.0, 0.0, 0.0, 0.0, 0.0))),
            #[cfg(target_os = "macos")]
            mac_video: None,
            quiet_dialog: None,
            nav: NavSel::All,
            sort: settings.sort_value(),
            view_mode,
            tile_scale,
            popup: None,
            popup_anchor_left: false,
            popup_anim: Tween::new(0.0),
            context_menu: None,
            search,
            search_focused: false,
            search_text: String::new(),
            search_open: false,
            search_dirty_at: None,
            filter_colors: Vec::new(),
            filter_exts: Vec::new(),
            filter_tags: Vec::new(),
            filter_uncategorized: false,
            filter_untagged: false,
            hist: Vec::new(),
            hist_ix: 0,
            landing_pending: false,
            tags_expanded: false,
            collapsed_folders: HashSet::new(),
            items: Rc::new(Vec::new()),
            rows: Rc::new(Vec::new()),
            total: 0,
            counts: Counts::default(),
            tags: Vec::new(),
            folders: Vec::new(),
            selection: Vec::new(),
            anchor_ix: None,
            sel_item: None,
            sel_items: Vec::new(),
            hovered_gallery_item: None,
            space_hold_opened_at: None,
            list_handle: VirtualListScrollHandle::new(),
            sidebar_w,
            clip_feed_w,
            pane_drag: None,
            sidebar_spring: Spring::new(if settings.sidebar_collapsed { 0.0 } else { sidebar_w }),
            inspector_spring: Spring::new(inspector_state.target_width()),
            sidebar_collapsed: settings.sidebar_collapsed,
            inspector_state,
            layout_sig: (255, 0, 0, 0, false),
            mason: Rc::new(Vec::new()),
            mason_bands: Rc::new(Vec::new()),
            mason_h: 0.0,
            cols: 4,
            tile_w: 210.0,
            avail_w: 900.0,
            content_w: 932.0,
            reset_scroll_pending: false,
            last_frame: Instant::now(),
            hover: HashMap::new(),
            thumb_fade: HashMap::new(),
            thumb_faded: HashSet::new(),
            roll_total: RollingNumber::new(0),
            view_fade: Tween::new(1.0),
            loading: DelayedLoading::new(),
            card_exit: CardExitTracker::new(),
            deferred_query: None,
            view_gen: 0,
            load_error: None,
            dialog: None,
            overlay: None,
            quicklook_backdrop: None,
            reader: None,
            bridge: None,
            bridge_error: None,
            settings_tab: None,
            shortcuts_open: false,
            shortcut_query: String::new(),
            shortcut_search,
            bounds_saved: saved_window_bounds(window),
            bounds_pending: None,
            bounds_debounce_active: false,
            pair_connected: false,
            pair_conn_at: None,
            bridge_status: std::sync::Arc::new(std::sync::Mutex::new(
                fullfold_bridge::BridgeStatus {
                    video_capture_enabled: settings.video_capture_enabled,
                    ..Default::default()
                },
            )),
            article_meta: HashMap::new(),
            article_meta_pending: HashSet::new(),
            undo_trash: None,
            undo_status: None,
            hover_intent: hover_intent::HoverIntent::new(),
            notices: ui::notifications::NoticeCenter::new(),
            tag_picker_open: false,
            folder_picker_open: false,
            editing: None,
            import: None,
            import_hint: None,
            exif_open: false,
            clipboard_hint: None,
            drag_count: 0,
            capture_hotkey_ok: true,
            capture_import_pending: false,
            query_gen: 0,
            query_clear_on_apply: true,
            pending_deleted_folder: None,
            grid_focus: cx.focus_handle(),
            dialog_focus: cx.focus_handle(),
            focused_once: false,
            perf_on: std::env::var("FULLFOLD_PERF").is_ok(),
            frame_dts: VecDeque::with_capacity(240),
            frames_since_report: 0,
            update_state: update::State::Idle,
            update_pill_dismissed: false,
            whats_new_open: false,
            whats_new_scroll: ScrollHandle::new(),
            whats_new_measured: false,
            conn_quiet_open: false,
            quiet_bin_cache: None,
            cli_bin_cache: None,
            subscriptions: Vec::new(),
            settings,
            viewport_w: 1280.0,
            viewport_h: 820.0,
            native_glass: native_glass::NativeSidebarGlass::default(),
            quicklook_glass: quicklook_glass::NativeQuicklookBlur::default(),
            boot: Instant::now(),
            ready_logged: false,
        };
        // 窗口移动/缩放：只记最新矩形，2s 防抖落盘；拖完静止也能写回最终坐标。
        subs.push(cx.observe_window_bounds(window, |this, window, cx| {
            this.note_window_bounds(window, cx);
        }));
        // 退出应用（如 macOS ⌘Q）不一定走关窗回调：这里做最后一次兜底。
        subs.push(cx.on_app_quit(|this, _cx| {
            this.flush_pending_window_bounds();
            async {}
        }));
        app.subscriptions = subs;
        // 关闭窗口前把最终位置/尺寸落盘（最大化/全屏时保留上一次窗口态）。
        {
            let entity = cx.entity();
            window.on_window_should_close(cx, move |window, cx| {
                let saved = saved_window_bounds(window);
                entity.update(cx, |this, _| {
                    this.bounds_pending = None;
                    if let Some(saved) = saved {
                        this.persist_window_bounds(saved);
                    }
                });
                // 关窗即拆原生播放器：否则子 WebView / AVPlayer 会比主窗多活一拍。
                entity.update(cx, |this, _| {
                    this.video_webview.destroy();
                    #[cfg(target_os = "macos")]
                    {
                        this.mac_video = None;
                    }
                });
                true
            });
        }
        // 启动时自动检查更新：12h 节流、离线静默、性能基准模式跳过。
        app.schedule_auto_update_check(cx);

        // 内嵌快照里的外链：常驻等待，收到即交给系统浏览器。
        // 不能依赖 tick_animations 轮询——画面静止时 GPUI 不出帧，点击会没有反应。
        let snapshot_links = app.snapshot_webview.external_links();
        cx.spawn(async move |this, cx| {
            while let Ok(url) = snapshot_links.recv().await {
                crate::snapshot_webview::trace(format!("open external {url}"));
                let sent = this.update(cx, |this, _cx| this.bg.send(Job::OpenUrl(url)));
                if sent.is_err() {
                    break;
                }
            }
        })
        .detach();

        // 全局捕获热键：独立线程注册 Ctrl+Alt+V，命中后在 UI 线程读剪贴板走导入管线。
        let (hot_tx, hot_rx) = async_channel::unbounded::<hotkey::HotkeyEvent>();
        hotkey::spawn(hot_tx);
        cx.spawn(async move |this, cx| {
            while let Ok(ev) = hot_rx.recv().await {
                match ev {
                    hotkey::HotkeyEvent::Registered(ok) => {
                        let _ = this.update(cx, |this, cx| {
                            this.capture_hotkey_ok = ok;
                            if !ok {
                                this.notify_important(
                                    "hotkey-occupied",
                                    "全局捕获快捷键被占用",
                                    "Ctrl+Alt+V 已被其他应用占用，捕获快捷键暂不可用。",
                                    true,
                                    None,
                                );
                                cx.notify();
                            }
                        });
                    }
                    hotkey::HotkeyEvent::Pressed => {
                        let _ = this.update(cx, |this, cx| {
                            this.handle_global_capture(cx);
                        });
                    }
                }
            }
        })
        .detach();

        // 后台消息唤醒：列表缩略图/阅读正文等 Job 常在「最后一帧 layout」里发出，
        // 若等下一次鼠标移动才 pump_bg，封面会一直空白、阅读区停在载入态。
        // 常驻监听后台的轻量唤醒信号，收到即重绘并消费消息；空闲时零轮询。
        {
            let wake = app.bg.wake_rx.clone();
            cx.spawn(async move |this: gpui_kit::WeakEntity<AppView>, cx: &mut gpui_kit::AsyncApp| {
                while wake.recv().await.is_ok() {
                    let alive = this.update(cx, |_, cx| cx.notify()).is_ok();
                    if !alive {
                        break;
                    }
                }
            })
            .detach();
        }

        // 内嵌视频播放器的 IPC 事件：常驻等待，收到即同步进度/处理错误与快捷键。
        // 通道空闲时零唤醒；播放中的 150ms 节流上报会驱动进度条重绘。
        {
            let events = app.video_events_rx.clone();
            cx.spawn(async move |this: gpui_kit::WeakEntity<AppView>, cx: &mut gpui_kit::AsyncApp| {
                while let Ok((generation, event)) = events.recv().await {
                    let alive = this
                        .update(cx, |this, cx| {
                            // 切视频/关预览后旧页面的进度与错误一律丢弃，避免串台。
                            if this.video_webview.generation() != generation {
                                return;
                            }
                            this.apply_video_event(event, cx);
                            cx.notify();
                        })
                        .is_ok();
                    if !alive {
                        break;
                    }
                }
            })
            .detach();
        }

        if fake {
            app.bg.send(Job::SetFake);
        } else if let Some(path) = demo_lib {
            app.bg.send(Job::Open {
                path: PathBuf::from(path),
            });
        } else if let Some(last) = app.settings.last.clone() {
            app.bg.send(Job::Open {
                path: PathBuf::from(last),
            });
        } else {
            app.open_welcome(false);
        }
        app
    }

    /// 「设置 → 软件更新 → 查看本版新变化」：关设置、退出专注阅读、展开侧栏并重新唤出同一张卡片。
    pub fn reveal_whats_new(&mut self, cx: &mut Context<Self>) {
        self.close_settings();
        self.context_menu = None;
        self.popup = None;
        let plan = whats_new::reveal_plan(self.clip_focus_mode, self.sidebar_collapsed);
        let sidebar_changed = self.sidebar_collapsed != plan.sidebar_collapsed;
        self.clip_focus_mode = plan.clip_focus_mode;
        self.sidebar_collapsed = plan.sidebar_collapsed;
        self.sidebar_spring.set(self.sidebar_w);
        self.whats_new_scroll.set_offset(point(px(0.), px(0.)));
        self.whats_new_measured = false;
        self.whats_new_open = true;
        let current = env!("CARGO_PKG_VERSION").to_string();
        let version_changed = self.settings.last_seen_version.as_deref() != Some(current.as_str());
        if version_changed {
            self.settings.last_seen_version = Some(current);
        }
        if version_changed || sidebar_changed {
            self.save_preferences();
        }
        cx.notify();
    }

    /// 收起侧栏底部更新卡片（本次会话内不再出现，版本已提前记入已读）。
    pub fn dismiss_whats_new(&mut self, cx: &mut Context<Self>) {
        self.whats_new_open = false;
        self.whats_new_measured = false;
        cx.notify();
    }

    pub fn save_preferences(&mut self) {
        if self.is_fake {
            return;
        }
        self.settings.theme = self.theme_pref.as_str().to_string();
        self.settings.space = self.space.as_str().to_string();
        self.settings.view_mode = self.view_mode.as_str().to_string();
        self.settings.tile_scale = self.tile_scale.round().clamp(140.0, 360.0) as u32;
        self.settings.sidebar_width = self
            .sidebar_w
            .round()
            .clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W) as u32;
        self.settings.clip_feed_width = self
            .clip_feed_w
            .round()
            .clamp(CLIP_FEED_MIN_W, CLIP_FEED_MAX_W) as u32;
        self.settings.gallery_inspector_open = self.inspector_state.gallery_open();
        self.settings.set_sort(self.sort);
        self.settings.sidebar_collapsed = self.sidebar_collapsed;
        settings::save(&self.settings);
    }

    /// 立即把窗口矩形写进设置并落盘（防抖到期或关闭窗口时用）。
    fn persist_window_bounds(&mut self, bounds: window_state::SavedBounds) {
        if self.is_fake || !bounds.is_valid() {
            return;
        }
        self.bounds_saved = Some(bounds);
        self.settings.set_window_bounds(bounds);
        settings::save(&self.settings);
    }

    /// 窗口移动/缩放（`cx.observe_window_bounds`）：只记最新矩形，
    /// 由一次性 2s 防抖任务统一落盘；不做帧轮询，空闲不产生任何写盘与帧。
    fn note_window_bounds(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.is_fake {
            return;
        }
        let Some(saved) = saved_window_bounds(window) else {
            return;
        };
        if self.bounds_saved == Some(saved) && self.bounds_pending.is_none() {
            return;
        }
        self.bounds_pending = Some(saved);
        self.ensure_bounds_debounce(cx);
    }

    /// 起一个 2s 后落盘的防抖任务；已在跑就不再重复起（拖拽时事件再多也只有一个）。
    fn ensure_bounds_debounce(&mut self, cx: &mut Context<Self>) {
        if self.bounds_debounce_active || self.bounds_pending.is_none() {
            return;
        }
        self.bounds_debounce_active = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(2))
                .await;
            let _ = this.update(cx, |this, _cx| {
                this.bounds_debounce_active = false;
                this.flush_pending_window_bounds();
            });
        })
        .detach();
    }

    /// 把防抖期间攒下的最终矩形落盘；与上次一致时什么都不写。
    fn flush_pending_window_bounds(&mut self) {
        let Some(saved) = self.bounds_pending.take() else {
            return;
        };
        if self.bounds_saved == Some(saved) {
            return;
        }
        self.persist_window_bounds(saved);
    }

    /// 「同时收集网页与 X 视频」总开关：落盘 + 实时更新本地桥状态并轻提示。
    pub(crate) fn set_video_capture_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.settings.video_capture_enabled == enabled {
            return;
        }
        self.settings.video_capture_enabled = enabled;
        settings::save(&self.settings);
        if let Ok(mut status) = self.bridge_status.lock() {
            status.video_capture_enabled = enabled;
        }
        self.show_notice(
            if enabled {
                "已开启网页与 X 视频收集"
            } else {
                "已关闭视频收集，扩展后台将停止嗅探"
            }
            .into(),
        );
        cx.notify();
    }

    /// 侧栏收起/展开（工具栏胶囊、侧栏按钮、Cmd+\ 共用），并持久化偏好。
    pub(crate) fn set_sidebar_collapsed(&mut self, collapsed: bool) {
        self.sidebar_collapsed = collapsed;
        self.sidebar_spring
            .set(if collapsed { 0.0 } else { self.sidebar_w });
        self.save_preferences();
    }

    /// 把当前阅读页的正文首帧与大图登记为待释放，切文章/离开剪藏/关闭阅读时调用。
    pub(crate) fn queue_reader_image_releases(&mut self) {
        let old_item = self.clip_reader.as_ref().and_then(|c| c.item.clone());
        let mut paths: Vec<PathBuf> = self
            .clip_reader
            .as_ref()
            .map(|c| c.image_overrides.values().cloned().collect())
            .unwrap_or_default();
        if let Some(item) = old_item.filter(|i| i.kind == ItemKind::Image) {
            if let Some(path) = self.orig_cache.get(&item.id) {
                paths.push(path.clone());
            }
            if let Some(path) = self.thumbs.get(&item.id, 1024) {
                paths.push(path);
            }
            if let Some(path) = self.thumbs.get(&item.id, 512) {
                paths.push(path);
            }
        }
        self.pending_image_releases.extend(paths);
    }

    pub fn set_space(&mut self, next: AppSpace, window: &mut Window, cx: &mut Context<Self>) {
        if self.space == next {
            return;
        }
        if self.space == AppSpace::Clips && next == AppSpace::Gallery {
            self.queue_reader_image_releases();
        }
        self.dismiss_preview_immediately();
        self.hovered_gallery_item = None;
        self.break_view_motion();
        self.space = next;
        // 切空间立刻释放 WebView2 / AVPlayer，不等待空闲计时。
        self.snapshot_webview.destroy();
        self.video_webview.destroy();
        #[cfg(target_os = "macos")]
        {
            self.mac_video = None;
        }
        self.clip_focus_mode = false;
        self.context_menu = None;
        self.popup = None;
        self.hover_intent.reset();
        // 剪藏与图库的文件夹和标签互相隔离，切换空间时重置跨空间的导航与筛选
        if matches!(
            self.nav,
            NavSel::Unread | NavSel::Highlighted | NavSel::Folder(_) | NavSel::Tag(_)
        ) {
            self.nav = NavSel::All;
        }
        self.filter_tags.clear();
        self.filter_colors.clear();
        self.filter_exts.clear();
        // 整理状态筛选属于「全部」视图，切空间时与其他筛选一并清空。
        self.filter_uncategorized = false;
        self.filter_untagged = false;
        if next != AppSpace::Gallery {
            // 内容类型筛选是图库专属，离开图库必须清掉，避免剪藏出现无法清除的筛选条。
            self.media_kind_filter = None;
        }
        // 图库恢复偏好（默认展开），剪藏收起（按需悬浮）；切空间不写偏好。
        self.inspector_state.switch_space(next);
        self.inspector_spring
            .set(self.inspector_state.target_width());
        self.layout_sig = (255, 0, 0, 0, false);
        self.reset_scroll_pending = true;
        self.save_preferences();
        self.refresh_stats();
        self.request_query(true);
        self.restart_view_fade();
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    pub fn has_top_banner(&self) -> bool {
        (self.space == AppSpace::Clips && self.search_open)
            || self.nav == NavSel::Trash
            || self.has_active_filters()
    }

    pub fn has_active_filters(&self) -> bool {
        !self.search_text.trim().is_empty()
            || !self.filter_tags.is_empty()
            || !self.filter_colors.is_empty()
            || !self.filter_exts.is_empty()
            || self.filter_uncategorized
            || self.filter_untagged
            // 内容类型筛选只属于图库：带进剪藏会变成清不掉的空白条。
            || (self.space == AppSpace::Gallery && self.media_kind_filter.is_some())
    }

    pub fn current_folder_id(&self) -> Option<FolderId> {
        match &self.nav {
            NavSel::Folder(id) => Some(id.clone()),
            _ => None,
        }
    }

    // ---------- 库与欢迎层 ----------

    pub fn open_welcome(&mut self, can_cancel: bool) {
        // 欢迎页/换库都要立刻释放内嵌快照与视频子进程。
        self.snapshot_webview.destroy();
        self.video_webview.destroy();
        #[cfg(target_os = "macos")]
        {
            self.mac_video = None;
        }
        if self.welcome.is_some() {
            if let Some(w) = &mut self.welcome {
                w.can_cancel = can_cancel;
                w.busy = false;
                w.error = None;
            }
            return;
        }
        let mut anim = Spring::new(0.0);
        anim.set(1.0);
        self.welcome = Some(Welcome {
            anim,
            closing: false,
            busy: false,
            error: None,
            can_cancel,
        });
    }

    pub fn close_welcome(&mut self) {
        if let Some(w) = &mut self.welcome {
            if w.can_cancel {
                w.closing = true;
                w.anim.set(0.0);
            }
        }
    }

    fn attach_library(&mut self, info: LibraryInfo, window: &mut Window, cx: &mut Context<Self>) {
        // 全新安装 / 首次建库引导：更新卡必须保持安静，只静默记录版本号。
        // 必须在 remember() 写入 recent 之前判断，否则新装也会被当成老用户；
        // 同时要求没有上次库路径，避免「上次库失效、重新选库」的老用户被当成新装。
        let fresh_install = whats_new::is_fresh_install(
            self.settings.recent.is_empty(),
            self.settings.last.as_deref(),
        );
        let onboarding = fresh_install
            && self
                .welcome
                .as_ref()
                .map(|w| !w.can_cancel)
                .unwrap_or(false);
        // 触发判定也要在 remember()/save 之前完成，已读版本随同一次写盘落盘。
        let perf = self.perf_on
            || self.is_fake
            || boot_perf::enabled()
            || self.showcase_scene.is_some();
        let decision = whats_new::decide(
            self.settings.last_seen_version.as_deref(),
            env!("CARGO_PKG_VERSION"),
            fresh_install,
            onboarding,
            perf,
        );
        if decision.record {
            self.settings.last_seen_version = Some(env!("CARGO_PKG_VERSION").to_string());
        }
        // 换库：旧库的离线快照/视频播放器立刻释放，避免继续持有旧库路径的 WebView。
        self.snapshot_webview.destroy();
        self.video_webview.destroy();
        #[cfg(target_os = "macos")]
        {
            self.mac_video = None;
        }
        self.bg.root = Some(info.root.clone());
        self.lib = Some(info.clone());
        self.thumbs.clear();
        self.image_cache.update(cx, |cache, cx| cache.clear(window, cx));
        self.pending_image_releases.clear();
        self.orig_cache.clear();
        self.orig_pending.clear();
        self.orig_failed.clear();
        self.items = Rc::new(Vec::new());
        self.total = 0;
        self.selection.clear();
        self.anchor_ix = None;
        self.sel_item = None;
        self.sel_items.clear();
        self.overlay = None;
        self.clear_quicklook_backdrop();
        self.hovered_gallery_item = None;
        self.space_hold_opened_at = None;
        self.reader = None;
        self.clip_reader = None;
        self.quiet_dialog = None;
        self.article_meta.clear();
        self.article_meta_pending.clear();
        self.thumb_fade.clear();
        self.thumb_faded.clear();
        self.dialog = None;
        self.editing = None;
        self.context_menu = None;
        self.undo_trash = None;
        self.undo_status = None;
        self.loading.reset();
        self.break_view_motion();
        self.load_error = None;
        self.collapsed_folders.clear();
        self.clip_focus_mode = false;
        self.clip_kind_filter = None;
        self.media_kind_filter = None;
        self.inspector_state.switch_space(self.space);
        self.inspector_spring
            .set(self.inspector_state.target_width());
        self.nav = NavSel::All;
        // 首屏落点：计数回来后收件箱有货则切到收件箱，否则留在全部。
        // 宣发场景与性能基准（FULLFOLD_PERF）保持「全部」，避免实测对象被收件箱子集替换。
        self.landing_pending = self.showcase_scene.is_none() && !boot_perf::enabled();
        self.search_open = false;
        self.search_focused = false;
        self.search_dirty_at = None;
        self.search_text.clear();
        let search = self.search.clone();
        search.update(cx, |state, cx| state.set_value("", window, cx));
        self.filter_colors.clear();
        self.filter_exts.clear();
        self.filter_tags.clear();
        self.filter_uncategorized = false;
        self.filter_untagged = false;
        self.hist.clear();
        self.hist_ix = 0;
        self.hist_push();
        self.layout_sig = (255, 0, 0, 0, false);
        self.reset_scroll_pending = true;
        self.roll_total = RollingNumber::new(0);
        if !self.is_fake {
            self.settings.remember(&info.root.display().to_string());
            self.save_preferences();
        }
        self.whats_new_open = decision.show && whats_new::current_release().is_some();
        self.whats_new_measured = false;
        self.whats_new_scroll.set_offset(point(px(0.), px(0.)));
        // 先取计数再查列表：后台 FIFO 保证计数先到，避免全归档库闪一帧首次空库。
        self.refresh_stats();
        self.request_query(true);
        self.start_bridge(&info.root, &info.id);
        if let Some(w) = &mut self.welcome {
            w.closing = true;
            w.anim.set(0.0);
        }
    }

    // ---------- 本地桥（浏览器扩展） ----------

    /// 打开库后启动桥；换库时旧句柄 drop 自动停，失败只记状态不崩。
    fn start_bridge(&mut self, root: &std::path::Path, lib_id: &str) {
        self.bridge = None;
        self.bridge_error = None;
        if let Ok(mut st) = self.bridge_status.lock() {
            st.library = Some(lib_id.to_string());
        }
        let pair_code = fullfold_bridge::generate_pair_code();
        let (capture_tx, capture_rx) =
            std::sync::mpsc::channel::<fullfold_bridge::CaptureRequest>();
        let (video_tx, video_rx) =
            std::sync::mpsc::channel::<fullfold_bridge::VideoCaptureRequest>();
        let staging = fullfold_core::staging_dir(root);
        let (job_tx, pending) = self.bg.forwarder();
        let video_job_tx = job_tx.clone();
        let video_pending = pending.clone();
        let _ = std::thread::Builder::new()
            .name("fullfold-bridge-relay".into())
            .spawn(move || {
                while let Ok(req) = capture_rx.recv() {
                    pending.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let _ = job_tx.send(Job::SaveCapture {
                        payload: req.payload,
                        reply: req.reply,
                    });
                }
            });
        // 视频请求走独立通道：上传字节已落 staging，这里只把元数据与路径转给后台线程。
        let _ = std::thread::Builder::new()
            .name("fullfold-bridge-video".into())
            .spawn(move || {
                while let Ok(req) = video_rx.recv() {
                    video_pending.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let job = match req.meta.attach_to.clone() {
                        Some(article_id) => Job::AttachVideo {
                            article_id,
                            slot: req.meta.slot,
                            name: req.meta.name.clone(),
                            temp_path: req.temp_path,
                            reply: req.reply,
                        },
                        None => Job::SaveVideo {
                            meta: req.meta,
                            temp_path: req.temp_path,
                            reply: req.reply,
                        },
                    };
                    if video_job_tx.send(job).is_err() {
                        break;
                    }
                }
            });
        let status = self.bridge_status.clone();
        let shared_backend = self.bg.shared_backend.clone();
        struct AppBridgeProvider {
            status: std::sync::Arc<std::sync::Mutex<fullfold_bridge::BridgeStatus>>,
            backend: std::sync::Arc<std::sync::Mutex<Option<bg::SharedBackend>>>,
        }
        impl fullfold_bridge::StatusProvider for AppBridgeProvider {
            fn status(&self) -> fullfold_bridge::BridgeStatus {
                let mut st = self
                    .status
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or_default();
                if let Some(b) = self.backend.lock().ok().and_then(|g| g.clone()) {
                    if let Ok(fs) = b.folders_for(Some(ScopeFilter::Clips)) {
                        st.folders = fs
                            .into_iter()
                            .map(|f| fullfold_bridge::BridgeFolder {
                                id: f.id,
                                name: f.name,
                                parent: f.parent,
                            })
                            .collect();
                    }
                    if let Ok(ts) = b.tags_for(Some(ScopeFilter::Clips)) {
                        st.tags = ts.into_iter().map(|t| t.name).collect();
                    }
                }
                st
            }
            fn check_url(&self, url: &str) -> Option<String> {
                let b = self.backend.lock().ok()?.clone()?;
                b.find_by_source_url(url).ok().flatten()
            }
        }
        let provider: std::sync::Arc<dyn fullfold_bridge::StatusProvider> =
            std::sync::Arc::new(AppBridgeProvider {
                status,
                backend: shared_backend,
            });
        let (port_start, port_end) = crate::edition::bridge_port_range();
        let config = fullfold_bridge::BridgeConfig::new(pair_code, capture_tx, provider)
            .with_token_path(fullfold_bridge::token_path_for(root))
            .with_port_range(port_start, port_end)
            .with_video(video_tx, staging);
        match fullfold_bridge::start(config) {
            Ok(handle) => {
                println!("BRIDGE listening on {}", handle.addr());
                self.bridge = Some(handle);
            }
            Err(error) => {
                self.bridge_error = Some(format!("本地桥启动失败：{error}"));
                self.notify_important(
                    "bridge-start",
                    "本地桥启动失败",
                    format!("浏览器扩展暂时无法连接：{error}"),
                    true,
                    Some(ui::notifications::NoticeAction::OpenConnections),
                );
            }
        }
    }

    /// 右上角按钮 / 顶栏 × 按钮 / Cmd(Ctrl)+I 共用的检查器开关。
    ///
    /// 图库空间会同步偏好并持久化；剪藏空间只切换本次悬浮显示。
    pub(crate) fn toggle_inspector(&mut self) {
        let was_collapsed = self.inspector_state.collapsed();
        let pref_changed = self.inspector_state.toggle(self.space);
        self.inspector_spring
            .set(self.inspector_state.target_width());
        if was_collapsed && !self.inspector_state.collapsed() {
            self.sync_clip_selection_with_reader();
        }
        if pref_changed {
            self.save_preferences();
        }
    }

    /// 显式展开或收起检查器，语义同 [`Self::toggle_inspector`]。
    pub(crate) fn set_inspector_open(&mut self, open: bool) {
        let was_collapsed = self.inspector_state.collapsed();
        let pref_changed = self.inspector_state.set_open(self.space, open);
        self.inspector_spring
            .set(self.inspector_state.target_width());
        if open && was_collapsed && !self.inspector_state.collapsed() {
            self.sync_clip_selection_with_reader();
        }
        if pref_changed {
            self.save_preferences();
        }
    }

    /// 剪藏：阅读栏还在展示文章、选中态却被清空时，把选中补回该文章。
    ///
    /// 剪藏三栏里「阅读栏显示哪篇」与「检查器显示哪篇」必须一致：`Esc` 清选区、
    /// 切空间后刷新列表（clear-on-apply）都只清选中而保留文章，不补回的话
    /// 展开悬浮检查器会显示「选择素材以查看详细信息」。
    fn sync_clip_selection_with_reader(&mut self) {
        let reader_id = self.clip_reader.as_ref().map(|c| c.id.clone());
        if !inspector_pref::needs_reader_selection(
            self.space,
            self.selection.is_empty(),
            reader_id.is_some(),
        ) {
            return;
        }
        let Some(id) = reader_id else {
            return;
        };
        self.anchor_ix = self.items.iter().position(|i| i.id == id);
        self.selection = vec![id];
        self.load_selection();
    }

    /// 统一 `E`：归档 / 取消归档当前选中项。
    ///
    /// 剪藏下若阅读区正打开文章而选中为空，先复用选区同步再归档。
    /// 全部选中项都已归档时执行「取消归档」，否则归档。
    pub(crate) fn archive_toggle_selection(&mut self, cx: &mut Context<Self>) {
        self.sync_clip_selection_with_reader();
        if self.selection.is_empty() {
            return;
        }
        let ids = self.selection.clone();
        let n = ids.len();
        // 状态来源：批量选中的完整条目、阅读区当前文章、以及单选缓存的 sel_item。
        // 单选走 `Job::Item` 只填 sel_item（sel_items 为空），漏掉它会让「已归档」
        // 条目在标签/文件夹/搜索结果等视图里按 E 再次归档而不是取消归档。
        let mut known: Vec<(ItemId, ItemStatus)> = self
            .sel_items
            .iter()
            .map(|i| (i.id.clone(), i.status))
            .collect();
        if let Some(item) = self.clip_reader.as_ref().and_then(|c| c.item.as_ref()) {
            known.push((item.id.clone(), item.status));
        }
        if let Some((id, item, _)) = self.sel_item.as_ref() {
            known.push((id.clone(), item.status));
        }
        let all_archived = selection_all_archived(&ids, &known, self.nav == NavSel::Archived);
        if all_archived {
            self.set_status_for(ids, ItemStatus::Filed, format!("已取消归档 {n} 项"), cx);
        } else {
            self.set_status_for(ids, ItemStatus::Archived, format!("已归档 {n} 项"), cx);
        }
    }

    /// 统一 `T` / `M`：为当前选中项打开标签 / 文件夹选择器。
    ///
    /// 选择器渲染在右侧检查器里：先补齐剪藏选区，再确保检查器展开。
    pub(crate) fn open_picker_for_selection(&mut self, tag: bool, cx: &mut Context<Self>) {
        self.sync_clip_selection_with_reader();
        if self.selection.is_empty() {
            return;
        }
        self.context_menu = None;
        self.popup = None;
        self.set_inspector_open(true);
        self.tag_picker_open = tag;
        self.folder_picker_open = !tag;
        cx.notify();
    }

    /// 已连接判定：本进程配对用过，或库内 token 文件已有 token。
    pub fn pair_connected_now(&mut self) -> bool {
        let Some(handle) = &self.bridge else {
            return false;
        };
        let used = handle.pair_code().used;
        let token_present = self
            .lib
            .as_ref()
            .map(|info| fullfold_bridge::token_path_for(&info.root))
            .filter(|path| path.is_file())
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .map(|v| {
                v.get("tokens")
                    .and_then(|t| t.as_array())
                    .map(|arr| !arr.is_empty())
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        used || token_present
    }

    // ---------- 消息处理 ----------

    fn pump_bg(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Ok(msg) = self.bg.rx.try_recv() {
            self.handle_msg(msg, window, cx);
        }
    }

    fn handle_msg(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        match msg {
            Msg::Opened(Ok(info)) => {
                println!(
                    "OPENED {} in {}ms proc={}ms",
                    info.root.display(),
                    self.boot.elapsed().as_millis(),
                    boot_perf::ms()
                );
                self.attach_library(info, window, cx);
            }
            Msg::Opened(Err(e)) => {
                if self.welcome.is_none() {
                    self.open_welcome(self.lib.is_some());
                }
                if let Some(w) = &mut self.welcome {
                    w.busy = false;
                    w.error = Some(e);
                }
            }
            Msg::Query { generation, page } => {
                if generation == self.query_gen {
                    match page {
                        Ok(page) => {
                            self.loading.finish(Instant::now());
                            self.load_error = None;
                            self.total = page.total;
                            if boot_perf::enabled() {
                                println!(
                                    "LIST total={} space={} proc={}ms",
                                    self.total,
                                    self.space.as_str(),
                                    boot_perf::ms()
                                );
                            }
                            let prev_preview = self.overlay.as_ref().map(|ov| {
                                (ov.index, ov.item_id.clone(), ov.mode)
                            });
                            let old_previewable: Vec<bool> = self
                                .items
                                .iter()
                                .map(|i| matches!(i.kind, ItemKind::Image | ItemKind::Video))
                                .collect();
                            self.items = Rc::new(page.items);
                            // 列表换血后悬停/长按目标都可能失效，先清掉避免误开旧下标。
                            self.hovered_gallery_item = None;
                            self.space_hold_opened_at = None;
                            // 新列表已到达：仍在列表里的离场条目继续隐藏等待下次刷新，
                            // 已被移除的条目立即释放，避免淡出结束后满透明度复活。
                            let present: HashSet<&str> =
                                self.items.iter().map(|i| i.id.as_str()).collect();
                            self.card_exit.retain_present(present, Instant::now());
                            self.roll_total.set(self.total);
                            if self.query_clear_on_apply {
                                self.selection.clear();
                                self.anchor_ix = None;
                                self.sel_item = None;
                                self.sel_items.clear();
                                self.tag_picker_open = false;
                                self.folder_picker_open = false;
                            } else {
                                // 保留仍然存在于当前视图中的选中项
                                let valid: HashSet<&str> =
                                    self.items.iter().map(|i| i.id.as_str()).collect();
                                self.selection.retain(|id| valid.contains(id.as_str()));
                                if self.selection.is_empty() {
                                    self.sel_item = None;
                                    self.sel_items.clear();
                                }
                            }
                            self.layout_sig = (255, 0, 0, 0, false);
                            // 剪藏三栏模式下：若当前右栏无内容（或当前项已不在列表），自动打开首条剪藏
                            if self.space == AppSpace::Clips {
                                let cur_valid = self
                                    .clip_reader
                                    .as_ref()
                                    .map(|c| self.items.iter().any(|i| i.id == c.id))
                                    .unwrap_or(false);
                                if !cur_valid {
                                    if let Some(first) = self.items.first().cloned() {
                                        self.selection = vec![first.id.clone()];
                                        self.anchor_ix = Some(0);
                                        self.load_selection();
                                        self.open_clip_in_pane(first.id, cx);
                                    } else {
                                        self.queue_reader_image_releases();
                                        self.clip_reader = None;
                                    }
                                } else if self.selection.is_empty() {
                                    // 阅读栏文章仍有效、选中却被刷掉了（Esc/清选区刷新）：
                                    // 把选中补回该文章，避免右侧检查器空态。
                                    self.sync_clip_selection_with_reader();
                                }
                            }
                            // 列表刷新后按 ID 对齐预览：换位置更新下标，被移除则顺延；
                            // 找不到可预览项时立即关闭，避免 overlay 悬空吞按键、视频窗口残留。
                            if let Some((old_index, old_id, mode)) = prev_preview {
                                if mode != PreviewMode::StandaloneVideo {
                                    let new_ids: Vec<ItemId> =
                                        self.items.iter().map(|item| item.id.clone()).collect();
                                    let new_previewable: Vec<bool> = self
                                        .items
                                        .iter()
                                        .map(|i| matches!(i.kind, ItemKind::Image | ItemKind::Video))
                                        .collect();
                                    match preview_index_after_refresh(
                                        old_index,
                                        old_id.as_deref(),
                                        &old_previewable,
                                        &new_ids,
                                        &new_previewable,
                                    ) {
                                        Some(ix) => {
                                            let id = self.items[ix].id.clone();
                                            let same = old_id.as_deref() == Some(id.as_str());
                                            if same {
                                                if let Some(ov) = &mut self.overlay {
                                                    ov.index = ix;
                                                    ov.item_id = Some(id.clone());
                                                }
                                            } else {
                                                // 换到另一条素材前先拆旧原生视频，避免子窗口残留。
                                                self.video_webview.destroy();
                                                #[cfg(target_os = "macos")]
                                                {
                                                    self.mac_video = None;
                                                }
                                                self.open_preview(ix);
                                                if let Some(ov) = &mut self.overlay {
                                                    ov.mode = mode;
                                                    ov.item_id = Some(id.clone());
                                                }
                                            }
                                            if !self.selection.iter().any(|selected| selected == &id) {
                                                self.selection = vec![id];
                                                self.anchor_ix = Some(ix);
                                                self.load_selection();
                                            }
                                        }
                                        None => {
                                            self.dismiss_preview_immediately();
                                            self.selection.clear();
                                            self.anchor_ix = None;
                                            self.sel_item = None;
                                            self.sel_items.clear();
                                        }
                                    }
                                }
                            }
                            if let Some(scene) = self.showcase_scene.take() {
                                match scene.as_str() {
                                    "gallery" => {
                                        if !self.items.is_empty() {
                                            self.select_index(0, false, cx);
                                        }
                                        self.inspector_state.force_open(true);
                                        self.inspector_spring.snap(INSPECTOR_W);
                                        self.sync_layout();
                                    }
                                    "settings" => {
                                        // 截图 / 自动化可用 FULLFOLD_SETTINGS_TAB 指定初始页签。
                                        let tab = match std::env::var("FULLFOLD_SETTINGS_TAB")
                                            .ok()
                                            .as_deref()
                                        {
                                            Some("general") => {
                                                ui::settings_modal::SettingsTab::General
                                            }
                                            Some("reader") => {
                                                ui::settings_modal::SettingsTab::Reader
                                            }
                                            Some("connections") => {
                                                ui::settings_modal::SettingsTab::Connections
                                            }
                                            _ => ui::settings_modal::SettingsTab::Extension,
                                        };
                                        self.open_settings(tab, cx);
                                    }
                                    _ => {}
                                }
                                cx.notify();
                            }
                            #[cfg(feature = "devtools")]
                            if self.clip_reader.is_some() || self.space == AppSpace::Gallery {
                                devtools::apply_after_list(self, window, cx);
                            }
                            if !self.ready_logged {
                                self.ready_logged = true;
                                println!(
                                    "READY total={} in {}ms proc={}ms",
                                    self.total,
                                    self.boot.elapsed().as_millis(),
                                    boot_perf::ms()
                                );
                            }
                        }
                        Err(e) => {
                            self.loading.finish(Instant::now());
                            self.load_error = Some(e.clone());
                            self.card_exit.clear();
                            self.show_notice(e);
                        }
                    }
                }
            }
            Msg::Counts(Ok(c)) => {
                let inbox = c.inbox;
                self.counts = c;
                if let Ok(mut st) = self.bridge_status.lock() {
                    st.inbox = inbox;
                }
                if self.landing_pending {
                    self.landing_pending = false;
                    if inbox > 0 && self.showcase_scene.is_none() {
                        self.nav = NavSel::Inbox;
                        self.request_query(true);
                        self.hist_push();
                        self.reset_scroll_pending = true;
                    }
                }
            }
            Msg::Tags(Ok(t)) => {
                if let Ok(mut st) = self.bridge_status.lock() {
                    st.tags = t.iter().map(|tc| tc.name.clone()).collect();
                }
                self.tags = t;
            }
            Msg::Folders(Ok(f)) => {
                if let Ok(mut st) = self.bridge_status.lock() {
                    st.folders = f
                        .iter()
                        .map(|fld| fullfold_bridge::BridgeFolder {
                            id: fld.id.clone(),
                            name: fld.name.clone(),
                            parent: fld.parent.clone(),
                        })
                        .collect();
                }
                self.folders = f;
            }
            Msg::Counts(Err(e)) | Msg::Tags(Err(e)) | Msg::Folders(Err(e)) => {
                self.show_notice(e);
            }
            Msg::Item { id, item, exif } => {
                if self.selection.first().map(|s| s == &id).unwrap_or(false) {
                    match item {
                        Ok(it) => self.sel_item = Some((id, it, exif.and_then(|e| e.ok()))),
                        Err(e) => {
                            self.show_notice(e);
                            self.sel_item = None;
                        }
                    }
                }
            }
            Msg::ArticleMeta { id, result } => {
                self.article_meta_pending.remove(&id);
                match result {
                    Ok((item, dir)) => {
                        let cover = item.cover.as_ref().and_then(|rel| {
                            dir.as_ref().map(|d| d.join(rel.replace('\\', "/")))
                        });
                        let meta = ArticleMeta {
                            author: item.author.clone(),
                            published_at: item.published_at.clone(),
                            reading_min: item.reading_min,
                            source_url: item.source_url.clone(),
                            cover,
                            dir,
                        };
                        if let Some(rd) = &mut self.reader {
                            if rd.id == id {
                                rd.author = meta.author.clone();
                                rd.published_at = meta.published_at.clone();
                                rd.source_url = meta.source_url.clone();
                                rd.reading_min = meta.reading_min;
                                rd.dir = meta.dir.clone();
                                rd.cover = meta.cover.clone();
                            }
                        }
                        self.article_meta.insert(id, Some(meta));
                    }
                    Err(_) => {
                        self.article_meta.insert(id, None);
                    }
                }
            }
            Msg::ArticleDoc { id, markdown } => {
                if let Some(rd) = &mut self.reader {
                    if rd.id == id {
                        match markdown {
                            Ok(text) => {
                                rd.markdown = Some(text);
                                rd.error = None;
                            }
                            Err(e) => {
                                rd.markdown = None;
                                rd.error = Some(e);
                            }
                        }
                    }
                }
            }
            Msg::ArticleFull {
                id,
                item,
                dir,
                markdown,
                snapshot,
            } => {
                self.apply_article_full(id, item, dir, markdown, snapshot, cx);
            }
            Msg::QuietDone(result) => match result {
                Ok(path) => self.show_notice(format!("已导出 {}", path.display())),
                Err(e) => self.notify_important(
                    "quiet-export",
                    "导出失败",
                    e,
                    true,
                    None,
                ),
            },
            Msg::QuietLibraries(res) => self.handle_quiet_libraries(res),
            Msg::QuietFolders { library, result } => self.handle_quiet_folders(library, result),
            Msg::QuietFolderCreated { library, result } => {
                self.handle_quiet_folder_created(library, result, window, cx);
            }
            Msg::QuietCliDone(res) => self.handle_quiet_cli_done(res),
            Msg::CaptureSaved {
                accepted,
                duplicates,
            } => {
                let msg = if duplicates > 0 {
                    format!("已收入收件箱 {accepted} 项，重复 {duplicates} 项")
                } else {
                    format!("已收入收件箱 {accepted} 项")
                };
                self.show_notice(msg);
                self.refresh_stats();
                self.request_query(false);
            }
            Msg::Items(items) => {
                self.sel_items = items;
            }
            Msg::Patched { id, result } => match result {
                Ok(item) => {
                    // 同步更新单选详情、多选列表与画廊卡片（确保星标/标题立即同步）
                    if matches!(&self.sel_item, Some((cur, _, _)) if cur == &id) {
                        let exif = self.sel_item.as_ref().and_then(|(_, _, e)| e.clone());
                        self.sel_item = Some((id.clone(), item.clone(), exif));
                    }
                    if let Some(slot) = self.sel_items.iter_mut().find(|i| i.id == id) {
                        *slot = item.clone();
                    }
                    if let Some(slot) = Rc::make_mut(&mut self.items)
                        .iter_mut()
                        .find(|i| i.id == id)
                    {
                        slot.title = item.title.clone();
                        slot.favorite = item.favorite;
                        slot.read = item.read;
                        slot.highlight_count = item.highlights.len();
                        slot.tags = item.tags.clone();
                    }
                    let mut sync_hl = false;
                    if let Some(clip) = &mut self.clip_reader {
                        // 以「正在展示的条目」为准，而不是目标 id：切条目期间
                        // clip.item 仍是上一篇，补丁回包不能提前把它换成新条目。
                        if clip.item.as_ref().is_some_and(|i| i.id == id) {
                            let prev_hl = clip
                                .item
                                .as_ref()
                                .map(|i| i.highlights.clone())
                                .unwrap_or_default();
                            sync_hl = prev_hl != item.highlights;
                            let mut next = item.clone();
                            // 阅读器会把正文里的远程图片补记进 failed_images；
                            // 回包只带核心层数据，这里重新补一次，避免提示条闪没。
                            if let Some(md) = clip.markdown.as_deref() {
                                ui::reader_pane::record_remote_images(&mut next.failed_images, md);
                            }
                            clip.item = Some(next);
                        }
                    }
                    if sync_hl {
                        self.sync_clip_highlights(cx);
                    }
                    self.refresh_stats();
                    if self.edit_may_change_view() {
                        self.defer_query_after_exit();
                    }
                }
                Err(e) => self.notify_important(
                    "patch-failed",
                    "修改未保存",
                    e,
                    true,
                    None,
                ),
            },
            Msg::OpDone { what, result } => match result {
                Ok(()) => {
                    self.refresh_stats();
                    match what {
                        "trash" => {
                            self.defer_query_after_exit();
                        }
                        "restore" | "purge" | "empty_trash" => {
                            self.request_query(true);
                        }
                        "patch_many" => {
                            self.load_selection();
                            self.defer_query_after_exit();
                        }
                        "delete_folder" => {
                            if let Some(del_id) = self.pending_deleted_folder.take() {
                                if self.nav == NavSel::Folder(del_id) {
                                    self.nav = NavSel::All;
                                    self.reset_scroll_pending = true;
                                }
                            }
                            self.load_selection();
                            self.request_query(false);
                        }
                        "create_folder"
                        | "rename_folder"
                        | "move_folder"
                        | "create_tag"
                        | "delete_tag" => {
                            self.load_selection();
                            self.request_query(false);
                        }
                        _ => {
                            if self.edit_may_change_view() {
                                self.request_query(false);
                            }
                        }
                    }
                }
                Err(e) => {
                    self.pending_deleted_folder = None;
                    self.notify_important(
                        "op-failed",
                        "操作未完成",
                        e,
                        true,
                        None,
                    );
                }
            },
            Msg::ImportProgress(p) => {
                if let Some(im) = &mut self.import {
                    if p.total > 0 {
                        im.target = (p.done as f32 / p.total as f32).clamp(0.0, 1.0);
                    } else {
                        im.target = (im.target + 0.07).min(0.9);
                    }
                }
                // 大批量后台导入：右上角持久进度卡，完成前一直可见。
                if p.total >= 10 {
                    let detail = if p.total > 0 {
                        let pct = (p.done * 100 / p.total).min(100);
                        format!("已完成 {pct}%（{} / {}）", p.done, p.total)
                    } else {
                        format!("已处理 {} 项", p.done)
                    };
                    self.notices
                        .update_card("import-progress", detail, Instant::now());
                }
            }
            Msg::ImportDone(result) => {
                self.import = None;
                self.notices.remove_card("import-progress");
                match result {
                    Ok(report) => {
                        for (name, reason) in &report.failed {
                            eprintln!("IMPORT failed {name}: {reason}");
                        }
                        let mut msg = if std::mem::take(&mut self.capture_import_pending) {
                            if report.failed.is_empty() {
                                format!(
                                    "已收入收件箱 {} 项，重复 {} 项",
                                    report.imported, report.duplicates
                                )
                            } else {
                                format!(
                                    "已收入收件箱 {} 项，重复 {} 项，失败 {} 项",
                                    report.imported,
                                    report.duplicates,
                                    report.failed.len()
                                )
                            }
                        } else if report.duplicates == 0 && report.failed.is_empty() {
                            format!("已导入 {} 张素材", report.imported)
                        } else {
                            format!(
                                "导入完成：新增 {}，重复 {}，失败 {}",
                                report.imported,
                                report.duplicates,
                                report.failed.len()
                            )
                        };
                        if let Some((name, reason)) = report.failed.first() {
                            msg.push_str(&format!("（{name}：{reason}）"));
                        }
                        self.show_notice(msg);
                        if !report.failed.is_empty() {
                            let sample = report
                                .failed
                                .iter()
                                .take(2)
                                .map(|f| f.0.clone())
                                .collect::<Vec<_>>()
                                .join("、");
                            self.notify_important(
                                "import-failed",
                                format!("导入未全部完成（失败 {} 项）", report.failed.len()),
                                format!("{sample}{}。可重试扫描或检查磁盘写入权限。",
                                    if report.failed.len() > 2 { " 等" } else { "" }),
                                true,
                                Some(ui::notifications::NoticeAction::RetryRescan),
                            );
                        }
                        self.refresh_stats();
                        self.request_query(false);
                    }
                    Err(e) => {
                        self.notify_important(
                            "import-failed",
                            "导入失败",
                            e,
                            true,
                            Some(ui::notifications::NoticeAction::RetryRescan),
                        );
                    }
                }
            }
            Msg::Thumb { id, px, path } => {
                match path {
                    Ok(p) => self.thumbs.insert(id, px, p),
                    Err(_) => self.thumbs.mark_failed(&id, px),
                }
                // 动图首帧/大图缩略图到达后要立刻重绘，否则 Detail 会停在加载提示。
                cx.notify();
            }
            Msg::OriginalPath { id, path } => {
                self.orig_pending.remove(&id);
                if let Ok(p) = path {
                    self.orig_failed.remove(&id);
                    self.orig_cache.insert(id.clone(), p.clone());
                    // 图片预览也要立刻从「正在加载原图」切到 Ready；不能只靠视频分支通知。
                    cx.notify();
                    // 视频预览打开时可能还没等到路径：回填后下一帧就能建 WebView。
                    // 按条目 ID 匹配而不是列表下标——删除后下标会前移，下标匹配会认错视频。
                    let current = self
                        .overlay
                        .as_ref()
                        .and_then(|ov| ov.video.as_ref())
                        .and_then(|v| v.id.as_ref())
                        .map(|vid| vid == &id)
                        .unwrap_or(false);
                    let mut filled = false;
                    if current {
                        if let Some(video) = self
                            .overlay
                            .as_mut()
                            .and_then(|ov| ov.video.as_mut())
                            .filter(|v| v.path.is_none())
                        {
                            video.path = Some(p);
                            video.error = None;
                            filled = true;
                        }
                    }
                    if filled {
                        // macOS 的 AVPlayer 要等真实路径就绪才能建；此时 overlay 借用已结束。
                        #[cfg(target_os = "macos")]
                        self.prepare_mac_video();
                        cx.notify();
                    }
                } else if let Err(reason) = path {
                    // 记下失败，渲染层据此显示「原图丢失」兜底卡，且不再重发请求。
                    self.orig_failed.insert(id, reason);
                    cx.notify();
                }
            }
            Msg::CopyReady {
                paths,
                image_bytes,
                error,
            } => {
                if let Some(err) = error {
                    self.show_notice(err);
                } else if let Some((bytes, ext)) = image_bytes {
                    let fmt = match ext.as_str() {
                        "jpg" | "jpeg" => ImageFormat::Jpeg,
                        "gif" => ImageFormat::Gif,
                        "webp" => ImageFormat::Webp,
                        "bmp" => ImageFormat::Bmp,
                        "tif" | "tiff" => ImageFormat::Tiff,
                        _ => ImageFormat::Png,
                    };
                    let img = Image::from_bytes(fmt, bytes);
                    cx.write_to_clipboard(ClipboardItem::new_image(&img));
                    self.show_notice("已复制原图到剪贴板".into());
                } else if !paths.is_empty() {
                    let joined = paths
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    cx.write_to_clipboard(ClipboardItem::new_string(joined));
                    self.show_notice(format!("已复制 {} 个文件路径到剪贴板", paths.len()));
                }
            }
            Msg::Notice(msg) => self.show_notice(msg),
            Msg::Rescanned(result) => {
                match result {
                    Ok(()) => self.show_notice("图库扫描完成".into()),
                    Err(e) => self.notify_failure("扫描图库失败", e),
                }
                self.request_query(false);
                self.refresh_stats();
            }
        }
        cx.notify();
    }

    /// 兼容旧调用：普通反馈统一走顶部状态 Toast（3s 自动淡出）。
    pub fn show_notice(&mut self, msg: String) {
        self.import_hint = None;
        self.notices
            .apply(ui::notifications::NoticeRequest::Status(msg), Instant::now());
    }

    /// 可撤销操作：顶部 Toast 停留 5s，带「撤销」按钮，撤销后原地变为「已恢复」。
    pub fn show_undo_notice(&mut self, msg: String) {
        self.import_hint = None;
        self.notices
            .apply(ui::notifications::NoticeRequest::Undo(msg), Instant::now());
    }

    /// 重要异常 / 不可忽略反馈：右上角持久通知卡，绝不自动消失。
    pub fn notify_important(
        &mut self,
        key: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
        danger: bool,
        action: Option<ui::notifications::NoticeAction>,
    ) {
        self.notices.apply(
            ui::notifications::NoticeRequest::Important {
                key: key.into(),
                title: title.into(),
                body: body.into(),
                tone: if danger {
                    ui::notifications::Tone::Danger
                } else {
                    ui::notifications::Tone::Neutral
                },
                action,
            },
            Instant::now(),
        );
    }

    /// 普通错误（操作未完成、导入失败等）：持久通知 + 可选重试。
    pub fn notify_failure(&mut self, title: impl Into<String>, body: impl Into<String>) {
        let title = title.into();
        self.notify_important(
            format!("failure:{title}"),
            title,
            body,
            true,
            Some(ui::notifications::NoticeAction::RetryRescan),
        );
    }

    /// Toast 上的「撤销」：优先回滚回收站，其次回滚状态变更。
    pub fn undo_from_toast(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if let Some(u) = self.undo_trash.take() {
            self.card_exit.cancel(&u.ids);
            self.deferred_query = None;
            self.bg.send(Job::Restore(u.ids));
            self.undo_status = None;
            self.notices.resolve_undo("已恢复", now);
            self.request_query(true);
            self.refresh_stats();
            cx.notify();
            return;
        }
        let Some(u) = self.undo_status.take() else {
            return;
        };
        let restored_ids: Vec<ItemId> = u.entries.iter().map(|(id, _)| id.clone()).collect();
        self.card_exit.cancel(&restored_ids);
        self.deferred_query = None;
        let mut groups: Vec<(ItemStatus, Vec<ItemId>)> = Vec::new();
        for (id, status) in u.entries {
            if let Some((_, ids)) = groups.iter_mut().find(|(s, _)| *s == status) {
                ids.push(id);
            } else {
                groups.push((status, vec![id]));
            }
        }
        for (status, mut ids) in groups {
            let patch = Patch {
                status: Some(status),
                ..Default::default()
            };
            if ids.len() == 1 {
                // 单条撤销走 Patch：后台回包会同步 clip_reader.item，顶栏归档图标立即复原。
                self.bg.send(Job::Patch {
                    id: ids.remove(0),
                    patch,
                });
            } else {
                self.bg.send(Job::PatchMany { ids, patch });
            }
        }
        self.notices.resolve_undo("已恢复", now);
        self.request_query(true);
        self.refresh_stats();
        cx.notify();
    }

    /// 纯图标顶栏：指针进入一个触发器。
    pub fn tip_enter(&mut self, group: &str, key: &str) {
        self.hover_intent.enter(group, key, Instant::now());
    }

    /// 纯图标顶栏：指针离开一个触发器。
    pub fn tip_leave(&mut self, group: &str, key: &str) {
        self.hover_intent.leave(group, key, Instant::now());
    }

    /// 纯图标顶栏：按下触发器后立刻收起提示，指针离开前不再重弹。
    pub fn tip_press(&mut self, _group: &str, _key: &str) {
        self.hover_intent.press();
    }

    fn edit_may_change_view(&self) -> bool {
        !self.search_text.trim().is_empty()
            || matches!(self.sort, Sort::TitleAsc | Sort::TitleDesc)
            || matches!(
                self.nav,
                NavSel::Unread
                    | NavSel::Inbox
                    | NavSel::Archived
                    | NavSel::Favorites
                    | NavSel::Highlighted
                    | NavSel::Uncategorized
                    | NavSel::Untagged
                    | NavSel::Tag(_)
                    | NavSel::Folder(_)
            )
            || !self.filter_colors.is_empty()
            || !self.filter_exts.is_empty()
            || !self.filter_tags.is_empty()
            || self.filter_uncategorized
            || self.filter_untagged
    }

    pub fn refresh_stats(&mut self) {
        let scope = Some(self.space.scope());
        self.bg.send(Job::Counts(scope));
        self.bg.send(Job::Tags(scope));
        self.bg.send(Job::Folders(scope));
    }

    pub fn start_import_into(&mut self, sources: Vec<ImportSource>, folder: Option<FolderId>) {
        self.import = Some(ImportAnim {
            progress: 0.0,
            target: 0.02,
        });
        self.import_hint = None;
        self.bg.send(Job::ImportInto { sources, folder });
    }

    pub fn import_from_clipboard(&mut self, folder: Option<FolderId>, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            self.show_notice("剪贴板里没有图片或文件".into());
            return;
        };
        let stamp = Local::now().format("%Y%m%d-%H%M%S");
        let mut sources: Vec<ImportSource> = Vec::new();
        for (idx, entry) in item.entries().iter().enumerate() {
            match entry {
                ClipboardEntry::Image(img) => {
                    let ext = if img.format() == ImageFormat::Jpeg {
                        "jpg"
                    } else {
                        "png"
                    };
                    let suffix = if idx == 0 {
                        String::new()
                    } else {
                        format!("-{}", idx + 1)
                    };
                    sources.push(ImportSource::Bytes {
                        bytes: img.bytes().to_vec(),
                        filename: format!("剪贴板_{stamp}{suffix}.{ext}"),
                    });
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    sources.push(ImportSource::Paths(paths.paths().to_vec()));
                }
                _ => {}
            }
        }
        if sources.is_empty() {
            self.show_notice("剪贴板里没有可导入的图片".into());
        } else {
            self.start_import_into(sources, folder);
        }
    }

    /// 全局捕获（Ctrl+Alt+V）：图片字节或图片路径 → 导入当前库（默认收入收件箱）。
    /// 文本 / 空剪贴板只提示；不改窗口焦点、不前置。
    pub fn handle_global_capture(&mut self, cx: &mut Context<Self>) {
        if self.lib.is_none() {
            self.show_notice("先打开一个图库".into());
            cx.notify();
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            self.show_notice("剪贴板里没有图片".into());
            cx.notify();
            return;
        };
        let stamp = Local::now().format("%Y%m%d-%H%M%S");
        let mut sources: Vec<ImportSource> = Vec::new();
        for (idx, entry) in item.entries().iter().enumerate() {
            match entry {
                ClipboardEntry::Image(img) => {
                    let ext = if img.format() == ImageFormat::Jpeg {
                        "jpg"
                    } else {
                        "png"
                    };
                    let suffix = if idx == 0 {
                        String::new()
                    } else {
                        format!("-{}", idx + 1)
                    };
                    sources.push(ImportSource::Bytes {
                        bytes: img.bytes().to_vec(),
                        filename: format!("剪贴板_{stamp}{suffix}.{ext}"),
                    });
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    sources.push(ImportSource::Paths(paths.paths().to_vec()));
                }
                _ => {}
            }
        }
        if sources.is_empty() {
            self.show_notice("剪贴板里没有图片".into());
            cx.notify();
            return;
        }
        self.capture_import_pending = true;
        self.start_import_into(sources, None);
        cx.notify();
    }

    // ---------- 通用动作（供快捷键 / 右键菜单 / 检查器 / 预览复用） ----------

    pub fn trash_items(&mut self, ids: Vec<ItemId>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        let count = ids.len();
        let exiting: Vec<String> = ids
            .iter()
            .filter(|id| self.items.iter().any(|i| &i.id == *id))
            .cloned()
            .collect();
        self.card_exit.begin(exiting, Instant::now());
        self.undo_trash = Some(UndoTrash { ids: ids.clone() });
        self.undo_status = None;
        self.selection.retain(|s| !ids.contains(s));
        self.load_selection();
        self.bg.send(Job::Trash(ids));
        self.show_undo_notice(format!("已将 {count} 项移入回收站"));
        cx.notify();
    }

    #[allow(dead_code)]
    pub fn undo_last_trash(&mut self, cx: &mut Context<Self>) {
        self.undo_from_toast(cx);
    }

    /// 批量改状态（收件箱整理 / 归档 / 取消归档）。
    /// 先发补丁再发查询：后台线程 FIFO，查询一定看到新状态。
    /// 记录这些条目改动前的状态，供 Toast「撤销」逐组回滚。
    fn previous_statuses(&self, ids: &[ItemId]) -> Option<Vec<(ItemId, ItemStatus)>> {
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let prev = self
                .sel_item
                .as_ref()
                .filter(|(cur, _, _)| cur == id)
                .map(|(_, item, _)| item.status)
                .or_else(|| {
                    self.sel_items
                        .iter()
                        .find(|item| &item.id == id)
                        .map(|item| item.status)
                })
                .or_else(|| {
                    self.clip_reader
                        .as_ref()
                        .and_then(|clip| clip.item.as_ref())
                        .filter(|item| &item.id == id)
                        .map(|item| item.status)
                })?;
            out.push((id.clone(), prev));
        }
        Some(out)
    }

    pub fn set_status_for(
        &mut self,
        ids: Vec<ItemId>,
        status: ItemStatus,
        toast: String,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        let leaves_view = match &self.nav {
            NavSel::Archived => status != ItemStatus::Archived,
            NavSel::Trash => false,
            NavSel::Inbox => status != ItemStatus::Inbox,
            // 「全部 / 收藏 / 未读 / 文件夹 / 标签」等视图都排除已归档条目。
            _ => status == ItemStatus::Archived,
        };
        if leaves_view {
            let exiting: Vec<String> = ids
                .iter()
                .filter(|id| self.items.iter().any(|i| &i.id == *id))
                .cloned()
                .collect();
            self.card_exit.begin(exiting, Instant::now());
        }
        let prev = self.previous_statuses(&ids);
        let patch = Patch {
            status: Some(status),
            ..Default::default()
        };
        if ids.len() == 1 {
            self.bg.send(Job::Patch {
                id: ids[0].clone(),
                patch,
            });
        } else {
            self.bg.send(Job::PatchMany { ids, patch });
        }
        self.selection.clear();
        self.load_selection();
        self.defer_query_after_exit();
        match prev {
            Some(entries) if entries.iter().any(|(_, s)| *s != status) => {
                self.undo_trash = None;
                self.undo_status = Some(UndoStatus { entries });
                self.show_undo_notice(toast);
            }
            _ => {
                self.undo_status = None;
                self.show_notice(toast);
            }
        }
        cx.notify();
    }

    pub fn toggle_favorite_for(&mut self, ids: Vec<ItemId>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        let all_fav = ids.iter().all(|id| {
            self.items
                .iter()
                .find(|i| &i.id == id)
                .map(|i| i.favorite)
                .unwrap_or(false)
        });
        let next = !all_fav;
        // 乐观更新本地视图星标
        {
            let list = Rc::make_mut(&mut self.items);
            for it in list.iter_mut() {
                if ids.contains(&it.id) {
                    it.favorite = next;
                }
            }
        }
        if let Some((cur_id, cur_item, _)) = &mut self.sel_item {
            if ids.contains(cur_id) {
                cur_item.favorite = next;
            }
        }
        if let Some(clip) = &mut self.clip_reader {
            if let Some(it) = &mut clip.item {
                if ids.contains(&it.id) {
                    it.favorite = next;
                }
            }
        }
        let patch = Patch {
            favorite: Some(next),
            ..Default::default()
        };
        if ids.len() == 1 {
            self.bg.send(Job::Patch {
                id: ids[0].clone(),
                patch,
            });
        } else {
            self.bg.send(Job::PatchMany { ids, patch });
        }
        cx.notify();
    }

    pub fn set_read_for(
        &mut self,
        ids: Vec<ItemId>,
        read: bool,
        show_toast: bool,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        {
            let list = Rc::make_mut(&mut self.items);
            for it in list.iter_mut() {
                if ids.contains(&it.id) {
                    it.read = read;
                }
            }
        }
        if let Some((cur_id, cur_item, _)) = &mut self.sel_item {
            if ids.contains(cur_id) {
                cur_item.read = read;
            }
        }
        if let Some(clip) = &mut self.clip_reader {
            if let Some(it) = &mut clip.item {
                if ids.contains(&it.id) {
                    it.read = read;
                }
            }
        }
        let patch = Patch {
            read: Some(read),
            ..Default::default()
        };
        if ids.len() == 1 {
            self.bg.send(Job::Patch {
                id: ids[0].clone(),
                patch,
            });
        } else {
            self.bg.send(Job::PatchMany { ids, patch });
        }
        if show_toast {
            self.show_notice(if read {
                "已标为已读".into()
            } else {
                "已标为未读".into()
            });
        }
        cx.notify();
    }

    pub fn add_items_to_folder(&mut self, ids: Vec<ItemId>, folder_id: FolderId, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        let folder_name = self
            .folders
            .iter()
            .find(|f| f.id == folder_id)
            .map(|f| f.name.clone())
            .unwrap_or_else(|| "文件夹".into());
        let count = ids.len();
        let patch = Patch {
            add_folders: vec![folder_id],
            ..Default::default()
        };
        if ids.len() == 1 {
            self.bg.send(Job::Patch {
                id: ids[0].clone(),
                patch,
            });
        } else {
            self.bg.send(Job::PatchMany { ids, patch });
        }
        self.show_notice(format!("已将 {count} 项归入「{folder_name}」"));
        cx.notify();
    }

    pub fn add_tag_to_items(&mut self, ids: Vec<ItemId>, tag: String, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        let count = ids.len();
        let patch = Patch {
            add_tags: vec![tag.clone()],
            ..Default::default()
        };
        if ids.len() == 1 {
            self.bg.send(Job::Patch {
                id: ids[0].clone(),
                patch,
            });
        } else {
            self.bg.send(Job::PatchMany { ids, patch });
        }
        self.show_notice(format!("已为 {count} 项添加标签 #{tag}"));
        cx.notify();
    }

    pub fn export_items(&mut self, ids: Vec<ItemId>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let Some(handle) = rfd::AsyncFileDialog::new()
                .set_title("选择导出目标文件夹")
                .pick_folder()
                .await
            else {
                return;
            };
            let dest_dir = handle.path().to_path_buf();
            let _ = this.update(cx, |this, cx| {
                this.bg.send(Job::Export { ids, dest_dir });
                cx.notify();
            });
        })
        .detach();
    }

    pub fn adjust_tile_scale(&mut self, delta: f32) {
        let next = if delta == 0.0 {
            215.0
        } else {
            (self.tile_scale + delta).clamp(140.0, 360.0)
        };
        if (next - self.tile_scale).abs() > 0.5 {
            self.tile_scale = next;
            self.layout_sig = (255, 0, 0, 0, false);
            self.save_preferences();
        }
    }

    pub fn original_for_preview(&mut self, id: &str) -> Option<PathBuf> {
        let cached = self.orig_cache.get(id).cloned();
        if let Some(path) = cached {
            return Some(path);
        }
        // 示范库没有真实本地原图：直接交给 Placeholder 色卡，不排后台任务。
        if self.fake_backend {
            return None;
        }
        // 失败条目绝不重发：否则 QuickLook/Detail 每帧都会打一次后台任务。
        if original_needs_request(
            false,
            self.orig_pending.contains(id),
            self.orig_failed.contains_key(id),
        ) {
            self.orig_pending.insert(id.to_string());
            self.bg.send(Job::OriginalForPreview(id.to_string()));
        }
        None
    }

    // ---------- 数据请求 ----------

    fn build_filter(&self) -> Filter {
        let mut filter = Filter {
            text: self.search_text.clone(),
            colors: self.filter_colors.clone(),
            exts: self.filter_exts.clone(),
            tags: self.filter_tags.clone(),
            scope: Some(self.space.scope()),
            kind: if self.space == AppSpace::Clips {
                self.clip_kind_filter
            } else {
                self.media_kind_filter
            },
            ..Default::default()
        };
        match &self.nav {
            NavSel::All => {
                // 整理状态只在「全部」下生效：未分类 = 没有文件夹，未标签 = 没有标签。
                filter.uncategorized = self.filter_uncategorized;
                filter.untagged = self.filter_untagged;
            }
            NavSel::Unread => filter.unread = true,
            NavSel::Inbox => filter.inbox = true,
            NavSel::Archived => filter.archived = true,
            NavSel::Favorites => filter.favorite = true,
            NavSel::Highlighted => filter.has_highlights = true,
            NavSel::Uncategorized => filter.uncategorized = true,
            NavSel::Untagged => filter.untagged = true,
            NavSel::Tag(t) => {
                if !filter.tags.contains(t) {
                    filter.tags.push(t.clone());
                }
            }
            NavSel::Folder(f) => filter.folders = vec![f.clone()],
            NavSel::Trash => filter.trashed = true,
        }
        filter
    }

    pub fn request_query(&mut self, clear_selection: bool) {
        self.query_gen += 1;
        self.query_clear_on_apply = clear_selection;
        self.deferred_query = None;
        self.load_error = None;
        self.loading.start(Instant::now());
        self.bg.send(Job::Query {
            generation: self.query_gen,
            filter: self.build_filter(),
            sort: self.sort,
        });
    }

    /// 数据已立即提交，但把本地列表刷新推迟到离场动画之后；
    /// - 统一 `clear_selection = false`：只按新列表 retain 仍有效的选中项，绝不误清用户新选区；
    /// - 已有挂起刷新时保留更早的到期时间，连续快删不会无限推迟第一张卡的收拢；
    /// - 挂上视图代际，切视图后到期的刷新直接丢弃。
    fn defer_query_after_exit(&mut self) {
        if self.card_exit.active_count() == 0 {
            self.request_query(false);
            return;
        }
        let hold = ui::card_exit::EXIT_SHRINK_MS as u64 + 24;
        let due = Instant::now() + Duration::from_millis(hold);
        match self.deferred_query {
            Some((existing, _, generation)) if generation == self.view_gen && existing <= due => {}
            _ => self.deferred_query = Some((due, false, self.view_gen)),
        }
    }

    /// 切空间 / 导航 / 筛选 / 搜索历史时统一断开上一视图的离场与延迟刷新。
    fn break_view_motion(&mut self) {
        self.view_gen = self.view_gen.wrapping_add(1);
        self.card_exit.clear();
        self.deferred_query = None;
    }

    pub fn load_selection(&mut self) {
        self.exif_open = false;
        self.sel_item = None;
        self.sel_items.clear();
        match self.selection.len() {
            0 => {}
            1 => {
                self.bg.send(Job::Item {
                    id: self.selection[0].clone(),
                    want_exif: true,
                });
            }
            _ => {
                self.bg.send(Job::Items(self.selection.clone()));
            }
        }
    }

    pub fn select_index(&mut self, ix: usize, extend: bool, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let ix = ix.min(self.items.len() - 1);
        if extend {
            let anchor = self.anchor_ix.unwrap_or(ix);
            let (lo, hi) = if anchor <= ix {
                (anchor, ix)
            } else {
                (ix, anchor)
            };
            self.selection = self.items[lo..=hi].iter().map(|i| i.id.clone()).collect();
        } else {
            self.selection = vec![self.items[ix].id.clone()];
            self.anchor_ix = Some(ix);
        }
        self.load_selection();
        if self.space == AppSpace::Clips && self.selection.len() == 1 {
            self.open_clip_in_pane(self.selection[0].clone(), cx);
        }
        self.scroll_index_into_view(ix);
        cx.notify();
    }

    fn scroll_index_into_view(&self, ix: usize) {
        if self.space == AppSpace::Clips {
            self.list_handle
                .scroll_to_item(ix + 1, ScrollStrategy::Nearest);
            return;
        }
        match self.view_mode {
            ViewMode::List => {
                self.list_handle
                    .scroll_to_item(ix + 1, ScrollStrategy::Nearest);
            }
            ViewMode::Rows => {
                let row = ix / self.cols.max(1);
                self.list_handle
                    .scroll_to_item(row + 1, ScrollStrategy::Nearest);
            }
            ViewMode::Waterfall => {
                if let Some(card) = self.mason.get(ix) {
                    let viewport = self.list_handle.bounds().size.height.as_f32().max(200.0);
                    let cur_y = -self.list_handle.offset().y.as_f32();
                    let top_safe = TOP_SAFE_H + if self.has_top_banner() { TOP_BANNER_EXTRA_H } else { 0.0 };
                    if card.y < cur_y + top_safe {
                        let target = (card.y - top_safe - 12.0).max(0.0);
                        self.list_handle.set_offset(point(px(0.), px(-target)));
                    } else if card.y + card.h > cur_y + viewport - 24.0 {
                        let target = (card.y + card.h - viewport + 36.0).max(0.0);
                        self.list_handle.set_offset(point(px(0.), px(-target)));
                    }
                }
            }
        }
    }

    fn navigate_arrow(&mut self, dir: &str, shift: bool, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        let cur = self
            .selection
            .last()
            .and_then(|id| self.items.iter().position(|i| &i.id == id));
        let Some(cur_ix) = cur else {
            self.select_index(0, false, cx);
            return;
        };

        let next_ix = if self.space == AppSpace::Clips {
            match dir {
                "up" | "left" => cur_ix.saturating_sub(1),
                "down" | "right" => (cur_ix + 1).min(self.items.len() - 1),
                _ => cur_ix,
            }
        } else {
            match self.view_mode {
            ViewMode::List => match dir {
                "up" | "left" => cur_ix.saturating_sub(1),
                "down" | "right" => (cur_ix + 1).min(self.items.len() - 1),
                _ => cur_ix,
            },
            ViewMode::Rows => {
                let cols = self.cols.max(1);
                match dir {
                    "left" => cur_ix.saturating_sub(1),
                    "right" => (cur_ix + 1).min(self.items.len() - 1),
                    "up" => cur_ix.saturating_sub(cols),
                    "down" => (cur_ix + cols).min(self.items.len() - 1),
                    _ => cur_ix,
                }
            }
            ViewMode::Waterfall => {
                let Some(cur_card) = self.mason.get(cur_ix).copied() else {
                    return;
                };
                let cx0 = cur_card.x + self.tile_w * 0.5;
                let cy0 = cur_card.y + cur_card.h * 0.5;
                let mut best: Option<(usize, f32)> = None;
                for c in self.mason.iter() {
                    if c.ix == cur_ix {
                        continue;
                    }
                    let cx1 = c.x + self.tile_w * 0.5;
                    let cy1 = c.y + c.h * 0.5;
                    let dx = cx1 - cx0;
                    let dy = cy1 - cy0;
                    let (ok, score) = match dir {
                        "left" => (dx < -10.0, dx.abs() + dy.abs() * 2.2),
                        "right" => (dx > 10.0, dx.abs() + dy.abs() * 2.2),
                        "up" => (dy < -10.0 && dx.abs() < self.tile_w * 0.6, dy.abs() + dx.abs() * 4.0),
                        "down" => (dy > 10.0 && dx.abs() < self.tile_w * 0.6, dy.abs() + dx.abs() * 4.0),
                        _ => (false, f32::MAX),
                    };
                    if ok && best.map(|(_, s)| score < s).unwrap_or(true) {
                        best = Some((c.ix, score));
                    }
                }
                best.map(|(ix, _)| ix).unwrap_or(cur_ix)
            }
        }
        };
        self.select_index(next_ix, shift, cx);
    }

    pub fn on_tile_mouse_down(
        &mut self,
        ix: usize,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        if self.search_open {
            // 点击图片直接失焦关闭输入条，保留当前搜索词与结果！
            self.dismiss_search_bar(window, cx);
        }
        if ev.button != MouseButton::Left {
            return;
        }
        self.grid_focus.focus(window, cx);
        let mods = ev.modifiers;

        if ev.click_count >= 2 {
            if self.space == AppSpace::Clips {
                if let Some(item) = self.items.get(ix) {
                    if item.kind == ItemKind::Image {
                        self.open_preview_with_window(ix, window);
                    } else {
                        self.clip_focus_mode = !self.clip_focus_mode;
                        self.layout_sig = (255, 0, 0, 0, false);
                    }
                }
            } else {
                self.open_detail(ix, cx);
            }
            cx.notify();
            return;
        }

        let Some(item) = self.items.get(ix) else {
            return;
        };
        let id = item.id.clone();
        if mods.control || mods.platform {
            if let Some(pos) = self.selection.iter().position(|x| x == &id) {
                self.selection.remove(pos);
            } else {
                self.selection.push(id.clone());
                self.anchor_ix = Some(ix);
            }
        } else if mods.shift {
            let anchor = self.anchor_ix.unwrap_or(ix);
            let (lo, hi) = if anchor <= ix {
                (anchor, ix)
            } else {
                (ix, anchor)
            };
            self.selection = self.items[lo..=hi].iter().map(|i| i.id.clone()).collect();
        } else {
            self.selection = vec![id.clone()];
            self.anchor_ix = Some(ix);
        }
        // 不再强行弹开已手动关闭的检查器，避免瀑布流抖动
        self.load_selection();
        if self.space == AppSpace::Clips && self.selection.len() == 1 {
            self.open_clip_in_pane(id, cx);
        }
        cx.notify();
    }

    pub fn on_tile_right_click(
        &mut self,
        ix: usize,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.grid_focus.focus(window, cx);
        let Some(item) = self.items.get(ix) else {
            return;
        };
        let id = item.id.clone();
        if !self.selection.iter().any(|s| s == &id) {
            self.selection = vec![id.clone()];
            self.anchor_ix = Some(ix);
            self.load_selection();
        }
        self.context_menu = Some(ContextMenu {
            kind: ContextMenuKind::Item(id),
            pos,
        });
        cx.notify();
    }

    /// 清空 QuickLook 背景并把旧纹理入待释放队列。
    pub fn clear_quicklook_backdrop(&mut self) {
        quicklook_blur::retire_backdrop(
            &mut self.quicklook_backdrop,
            &mut self.pending_backdrop_releases,
        );
    }

    /// 替换 QuickLook 背景；旧纹理先入队，避免 RenderImage 泄漏。
    pub fn replace_quicklook_backdrop(&mut self, next: Option<quicklook_blur::Backdrop>) {
        quicklook_blur::replace_backdrop(
            &mut self.quicklook_backdrop,
            &mut self.pending_backdrop_releases,
            next,
        );
    }

    /// 每帧同步 macOS 快看原生虚化背板；不可用平台是空实现。
    fn sync_quicklook_glass(&self, window: &Window) {
        self.quicklook_glass.sync(self.quicklook_glass_frame(), window);
    }

    /// 原生虚化的显示条件与卡片矩形：仅快看、玻璃开关开启、入场动画可见时。
    fn quicklook_glass_frame(&self) -> Option<quicklook_glass::BlurFrame> {
        if !crate::palette::glass_enabled() || !quicklook_glass::supported() {
            return None;
        }
        let ov = self.overlay.as_ref()?;
        if ov.mode != PreviewMode::QuickLook {
            return None;
        }
        let alpha = ov.anim.value(Instant::now()).clamp(0.0, 1.0);
        if alpha <= 0.001 {
            return None;
        }
        Some(quicklook_glass::BlurFrame {
            card: crate::ui::overlay::quicklook_card_rect(self.viewport_w, self.viewport_h),
            alpha,
            dark: self.palette.is_dark,
        })
    }

    /// 能拿到 window 的预览入口：先抓当前软件画面，再打开 QuickLook。
    pub fn open_preview_with_window(&mut self, ix: usize, window: &mut Window) {
        let backdrop = quicklook_blur::capture(window);
        self.open_preview(ix);
        self.replace_quicklook_backdrop(backdrop);
    }

    pub fn open_preview(&mut self, ix: usize) {
        self.clear_quicklook_backdrop();
        if self.items.is_empty() {
            return;
        }
        self.space_hold_opened_at = None;
        let idx = ix.min(self.items.len() - 1);
        let mut st = PreviewState {
            mode: PreviewMode::QuickLook,
            index: idx,
            item_id: None,
            zoom: 1.0,
            pan: point(px(0.), px(0.)),
            drag: None,
            dragged: false,
            actual: false,
            anim: Tween::new(0.0),
            closing: false,
            video: None,
        };
        let mut video = None;
        if let Some(it) = self.items.get(idx) {
            st.item_id = Some(it.id.clone());
            if it.kind == ItemKind::Video {
                let mut preview = VideoPreview::new(
                    it.title.clone(),
                    it.duration_ms,
                    self.settings.video_muted,
                    false,
                );
                preview.id = Some(it.id.clone());
                video = Some(preview);
                // 视频文件路径经后台取回；就绪后由 Msg::OriginalPath 回填。
                let id = it.id.clone();
                if let Some(path) = self.orig_cache.get(&id) {
                    if let Some(v) = video.as_mut() {
                        v.path = Some(path.clone());
                    }
                } else if !self.orig_pending.contains(&id) {
                    self.orig_pending.insert(id.clone());
                    self.bg.send(Job::OriginalForPreview(id));
                }
            }
        }
        st.video = video;
        st.anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, Instant::now());
        self.overlay = Some(st);
        #[cfg(target_os = "macos")]
        self.prepare_mac_video();
        if let Some(it) = self.items.get(idx) {
            let id = it.id.clone();
            // 动图原图会把全部帧解码进内存（数百 MB 起），灯箱只用静态 1024 缩略图。
            if it.kind != ItemKind::Video && !is_animated_ext(&it.ext) {
                let _ = self.original_for_preview(&id);
            }
        }
    }

    /// 图库双击/Enter/胶片切换进入第 2 层内嵌详情。
    pub fn open_detail(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.space != AppSpace::Gallery || self.items.is_empty() {
            return;
        }
        let idx = ix.min(self.items.len() - 1);
        let Some(kind) = self.items.get(idx).map(|item| item.kind) else {
            return;
        };
        if !matches!(kind, ItemKind::Image | ItemKind::Video) {
            return;
        }
        // 从快看切详情时旧视频子窗口必须拆掉，避免两个舞台同时抢 WebView。
        self.video_webview.destroy();
        #[cfg(target_os = "macos")]
        {
            self.mac_video = None;
        }
        self.open_preview(idx);
        if let Some(ov) = &mut self.overlay {
            ov.mode = PreviewMode::Detail;
            ov.actual = false;
        }
        self.space_hold_opened_at = None;
        self.select_index(idx, false, cx);
    }

    /// 空格快看入口：优先已选，其次悬停；短按保留，长按松手关闭。
    fn open_quicklook_from_gallery(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.space != AppSpace::Gallery || self.items.is_empty() {
            return;
        }
        let idx = ix.min(self.items.len() - 1);
        let Some(kind) = self.items.get(idx).map(|item| item.kind) else {
            return;
        };
        if !matches!(kind, ItemKind::Image | ItemKind::Video) {
            return;
        }
        // 在浮层出现前抓当前屏幕：此时画面仍是完整图库，不是半透明浮层。
        let backdrop = quicklook_blur::capture(window);
        self.open_preview(idx);
        self.replace_quicklook_backdrop(backdrop);
        // 快看与详情共用同一个当前项：空格从悬停卡片进入时，右侧检查器一起跟上。
        self.select_index(idx, false, cx);
        self.space_hold_opened_at = Some(Instant::now());
    }

    /// 立即关闭任何预览层级（切空间/切导航用，不走关闭动画）。
    pub(crate) fn dismiss_preview_immediately(&mut self) {
        self.space_hold_opened_at = None;
        // 立即关闭也必须归还当前图片资源；QuickLook 的动画关闭在 tick 里单独释放。
        let release = self
            .overlay
            .as_ref()
            .filter(|ov| ov.video.is_none())
            .map(|ov| ov.index);
        if let Some(idx) = release {
            self.release_preview_image(idx);
        }
        self.video_webview.destroy();
        #[cfg(target_os = "macos")]
        {
            self.mac_video = None;
        }
        self.overlay = None;
        self.clear_quicklook_backdrop();
    }

    /// 灯箱当前展示的图片资源路径；动图永远走静态缩略图。
    fn preview_image_path(&mut self, idx: usize) -> Option<PathBuf> {
        let (id, ext) = {
            let item = self.items.get(idx)?;
            (item.id.clone(), item.ext.clone())
        };
        if is_animated_ext(&ext) {
            return self.thumbs.get(&id, 1024);
        }
        self.orig_cache
            .get(&id)
            .cloned()
            .or_else(|| self.thumbs.get(&id, 1024))
    }

    /// QuickLook/Detail 共用的原图加载入口：动图走 1024 静态首帧，静态图优先原图。
    /// 失败会落到 `Missing`，示范库直接 `Placeholder`，不会每帧重发后台任务。
    pub(crate) fn preview_asset_state(&mut self, idx: usize) -> PreviewAssetState {
        let Some((id, ext)) = self.items.get(idx).map(|item| (item.id.clone(), item.ext.clone()))
        else {
            return PreviewAssetState::Placeholder;
        };
        if is_animated_ext(&ext) {
            if self.fake_backend {
                return PreviewAssetState::Placeholder;
            }
            if let Some(path) = self.thumb_for(&id, 1024) {
                return PreviewAssetState::Ready(path);
            }
            if self.thumbs.failed(&id, 1024) {
                return PreviewAssetState::Missing("动图首帧缩略图生成失败".into());
            }
            return PreviewAssetState::Loading;
        }
        if let Some(reason) = self.orig_failed.get(&id) {
            return PreviewAssetState::Missing(reason.clone());
        }
        if let Some(path) = self.orig_cache.get(&id) {
            return PreviewAssetState::Ready(path.clone());
        }
        if self.fake_backend {
            return PreviewAssetState::Placeholder;
        }
        // 原图未就绪时先展示已有 1024 缩略图，同时只发一次原图请求。
        let thumb = self.thumb_for(&id, 1024);
        if !self.orig_pending.contains(&id) && !self.orig_failed.contains_key(&id) {
            let _ = self.original_for_preview(&id);
        }
        match thumb {
            Some(path) => PreviewAssetState::Ready(path),
            None => PreviewAssetState::Loading,
        }
    }

    fn release_preview_image(&mut self, idx: usize) {
        if let Some(path) = self.preview_image_path(idx) {
            self.pending_image_releases.push(path);
        }
    }

    /// 图库空格/Enter 的目标：优先已选，其次悬停卡片。
    fn gallery_target_index(&self) -> Option<usize> {
        self.selection
            .first()
            .and_then(|id| self.items.iter().position(|item| &item.id == id))
            .or(self.hovered_gallery_item)
            .filter(|ix| *ix < self.items.len())
    }

    /// Ctrl/Cmd+0：在适应窗口与实际大小之间切换。
    pub(crate) fn toggle_preview_actual(&mut self) {
        if let Some(ov) = &mut self.overlay {
            ov.actual = !ov.actual;
            ov.zoom = 1.0;
            ov.pan = point(px(0.), px(0.));
        }
    }

    pub fn preview_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        // 文章内嵌视频没有对应的列表条目：左右键不能跳进图库。
        if self
            .overlay
            .as_ref()
            .and_then(|ov| ov.video.as_ref())
            .map(|v| v.standalone)
            .unwrap_or(false)
        {
            return;
        }
        let n = self.items.len();
        if n == 0 {
            return;
        }
        let step = if delta >= 0 { 1isize } else { -1isize };
        let old_idx = self.overlay.as_ref().map(|ov| ov.index);
        let new_idx = if let Some(ov) = &mut self.overlay {
            let mut candidate = ov.index;
            for _ in 0..n {
                candidate = ((candidate as isize + step).rem_euclid(n as isize)) as usize;
                if self
                    .items
                    .get(candidate)
                    .map(|i| matches!(i.kind, ItemKind::Image | ItemKind::Video))
                    .unwrap_or(false)
                {
                    break;
                }
            }
            ov.index = candidate;
            ov.zoom = 1.0;
            ov.actual = false;
            ov.pan = point(px(0.), px(0.));
            candidate
        } else {
            return;
        };
        // 左右切图保留当前冻结背景，避免瞬间跳回纯色遮罩；只在关闭/尺寸变化时释放。
        let new_id = self.items.get(new_idx).map(|item| item.id.clone());
        if let Some(ov) = &mut self.overlay {
            ov.item_id = new_id;
        }
        if let Some(old) = old_idx.filter(|old| *old != new_idx) {
            self.release_preview_image(old);
        }
        // 同步更新主画廊选区，关闭预览后直接停留在最后看到的那张
        self.select_index(new_idx, false, cx);
        if let Some(it) = self.items.get(new_idx).cloned() {
            let id = it.id.clone();
            let muted = self.settings.video_muted;
            let video = if it.kind == ItemKind::Video {
                let mut v = VideoPreview::new(it.title.clone(), it.duration_ms, muted, false);
                v.id = Some(id.clone());
                if let Some(path) = self.orig_cache.get(&id) {
                    v.path = Some(path.clone());
                } else {
                    let _ = self.original_for_preview(&id);
                }
                Some(v)
            } else {
                None
            };
            if let Some(ov) = &mut self.overlay {
                ov.video = video;
                ov.zoom = 1.0;
                ov.pan = point(px(0.), px(0.));
            }
            self.video_webview.destroy();
            #[cfg(target_os = "macos")]
            self.prepare_mac_video();
            if it.kind != ItemKind::Video && !is_animated_ext(&it.ext) {
                let _ = self.original_for_preview(&id);
            }
        }
    }

    /// 预览中删除当前素材：GPUI 快捷键与 WebView 转发共用同一条路径。
    ///
    /// - 文章内嵌视频没有列表条目，删除/复制一律拦下；
    /// - 回收站里删除是彻底清除，先走确认弹窗；
    /// - 普通视图删除后停在原位置（下一条顶上来），最后一条回退上一条，删空则关预览。
    fn delete_current_preview_item(&mut self, cx: &mut Context<Self>) {
        let Some(ov) = self.overlay.as_ref() else {
            return;
        };
        self.space_hold_opened_at = None;
        if ov.video.as_ref().map(|v| v.standalone).unwrap_or(false) {
            return;
        }
        let ov_idx = ov.index;
        let mode = ov.mode;
        let Some(id) = self.items.get(ov_idx).map(|i| i.id.clone()) else {
            return;
        };
        if self.nav == NavSel::Trash {
            self.close_preview();
            self.open_confirm_purge_dialog(vec![id], cx);
            return;
        }
        let previewable: Vec<bool> = self
            .items
            .iter()
            .map(|i| matches!(i.kind, ItemKind::Image | ItemKind::Video))
            .collect();
        let target = preview_target_after_removal(ov_idx, &previewable);
        // 旧播放器先拆：否则移位后的列表项会复用上一个视频的 WebView/AVPlayer。
        self.video_webview.destroy();
        #[cfg(target_os = "macos")]
        {
            self.mac_video = None;
        }
        match target {
            Some(target) => {
                // 目标项此刻还在删除前的列表里：位于删除位之后就再 +1。
                let source = if target >= ov_idx { target + 1 } else { target };
                self.open_preview(source);
                // 预扣：`Msg::Query` 刷新后目标项正好落在 `target`，不会二次偏移。
                // 目标项此刻还在删除前的列表里（source）；选中它的稳定 ID，
                // 等 Msg::Query 回来后按 ID 对齐，绝不能先选中待删的 A。
                let target_id = self.items.get(source).map(|item| item.id.clone());
                if let Some(ov) = self.overlay.as_mut() {
                    ov.mode = mode;
                    // 查询回来前 source 仍是列表里真实存在的那一项；预扣 target 会
                    // 让这一帧渲染到待删的 A 上。等 Query 按 ID 对齐后再更新下标。
                    ov.index = source;
                    ov.item_id = target_id.clone();
                }
                if let Some(id) = target_id {
                    self.selection = vec![id];
                    self.anchor_ix = Some(target);
                    self.load_selection();
                }
                self.scroll_index_into_view(target);
                cx.notify();
            }
            None => self.close_preview(),
        }
        self.trash_items(vec![id], cx);
    }

    pub fn close_preview(&mut self) {
        self.space_hold_opened_at = None;
        let detail = self
            .overlay
            .as_ref()
            .map(|ov| ov.mode == PreviewMode::Detail)
            .unwrap_or(false);
        if detail {
            // 详情是内嵌工作区，没有浮层动画；立刻恢复图库，避免中间区闪一帧。
            if let Some(ov) = self.overlay.as_ref().filter(|ov| ov.video.is_none()) {
                let idx = ov.index;
                self.release_preview_image(idx);
            }
            self.overlay = None;
            self.clear_quicklook_backdrop();
        } else if let Some(ov) = &mut self.overlay {
            ov.closing = true;
            let now = Instant::now();
            ov.anim.retarget(0.0, OVERLAY_OUT_MS, Curve::EaseIn, now);
        }
        // 关闭动画立即暂停并隐藏原生子窗口，避免动画期间声音残留。
        self.video_webview.destroy();
        #[cfg(target_os = "macos")]
        {
            self.mac_video = None;
        }
    }

    // ---------- 软件内视频预览 ----------

    /// macOS：为当前预览准备 AVPlayer（默认静音），重复调用只换文件。
    #[cfg(target_os = "macos")]
    fn prepare_mac_video(&mut self) {
        let path = self
            .overlay
            .as_ref()
            .and_then(|ov| ov.video.as_ref())
            .and_then(|v| v.path.clone());
        let Some(path) = path else {
            self.mac_video = None;
            return;
        };
        let muted = self.settings.video_muted;
        let player = crate::video_player::VideoPlayer::new(&path, muted);
        if player.is_none() {
            if let Some(video) = self.overlay.as_mut().and_then(|ov| ov.video.as_mut()) {
                video.error = Some("无法创建系统视频播放器".to_string());
            }
        }
        self.mac_video = player;
    }

    /// 播放 / 暂停（控制条、空格、WebView 转发共用）。
    pub(crate) fn toggle_video_playback(&mut self, cx: &mut Context<Self>) {
        let Some(video) = self.overlay.as_mut().and_then(|ov| ov.video.as_mut()) else {
            return;
        };
        video.playing = !video.playing;
        let cmd = if video.playing { "play" } else { "pause" };
        self.video_webview.command(&format!("__ffCmd('{cmd}');"));
        #[cfg(target_os = "macos")]
        if let Some(player) = self.mac_video.as_mut() {
            if video.playing {
                player.play();
            } else {
                player.pause();
            }
        }
        cx.notify();
    }

    /// 静音切换：写回 `settings.video_muted`，下次播放沿用。
    pub(crate) fn toggle_video_muted(&mut self, cx: &mut Context<Self>) {
        let muted = !self.settings.video_muted;
        self.settings.video_muted = muted;
        settings::save(&self.settings);
        if let Some(video) = self.overlay.as_mut().and_then(|ov| ov.video.as_mut()) {
            video.muted = muted;
        }
        self.video_webview
            .command(&format!("__ffCmd('mute',{muted});"));
        #[cfg(target_os = "macos")]
        if let Some(player) = self.mac_video.as_mut() {
            player.set_muted(muted);
        }
        self.show_notice(if muted { "已静音" } else { "已取消静音" }.into());
        cx.notify();
    }

    /// 跳转播放位置（秒）。
    pub(crate) fn seek_video(&mut self, seconds: f64, cx: &mut Context<Self>) {
        if let Some(video) = self.overlay.as_mut().and_then(|ov| ov.video.as_mut()) {
            let target = seconds.clamp(0.0, video.duration.max(0.0));
            video.position = target;
            self.video_webview
                .command(&format!("__ffCmd('seek',{target});"));
            #[cfg(target_os = "macos")]
            if let Some(player) = self.mac_video.as_mut() {
                player.seek(target);
            }
            cx.notify();
        }
    }

    /// 打开文章内嵌视频（`files/video/` 链接）：同一套默认静音预览叠层。
    pub(crate) fn open_standalone_video(&mut self, path: PathBuf, title: String, cx: &mut Context<Self>) {
        let muted = self.settings.video_muted;
        let mut st = PreviewState {
            mode: PreviewMode::StandaloneVideo,
            index: 0,
            item_id: None,
            zoom: 1.0,
            pan: point(px(0.), px(0.)),
            drag: None,
            dragged: false,
            actual: false,
            anim: Tween::new(0.0),
            closing: false,
            video: Some(VideoPreview::new(title, 0, muted, true)),
        };
        if let Some(video) = st.video.as_mut() {
            video.path = Some(path);
        }
        st.anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, Instant::now());
        self.overlay = Some(st);
        #[cfg(target_os = "macos")]
        self.prepare_mac_video();
        cx.notify();
    }

    /// WebView IPC / 控制条事件：同步进度、处理错误与转发快捷键。
    fn apply_video_event(&mut self, event: video_webview::VideoEvent, cx: &mut Context<Self>) {
        use video_webview::VideoEvent;
        match event {
            VideoEvent::Ready { duration } => {
                if let Some(video) = self.overlay.as_mut().and_then(|ov| ov.video.as_mut()) {
                    if duration > 0.0 {
                        video.duration = duration;
                    }
                }
            }
            VideoEvent::State {
                playing,
                muted,
                position,
                duration,
            } => {
                if let Some(video) = self.overlay.as_mut().and_then(|ov| ov.video.as_mut()) {
                    if video.path.is_some() {
                        video.playing = playing;
                        video.muted = muted;
                        video.position = position;
                        if duration > 0.0 {
                            video.duration = duration;
                        }
                    }
                }
            }
            VideoEvent::Key(key) => self.handle_video_key(&key, cx),
            VideoEvent::Error(message) => {
                if let Some(video) = self.overlay.as_mut().and_then(|ov| ov.video.as_mut()) {
                    video.error = Some(format!("当前编码暂不支持软件内直接播放（{message}）"));
                    video.playing = false;
                }
                self.video_webview.destroy();
            }
        }
    }

    /// WebView 拿到焦点时转发回来的按键：等价于 GPUI 层的同一动作。
    fn handle_video_key(&mut self, key: &str, cx: &mut Context<Self>) {
        // 预览已关或上层有模态/浮层（设置、速查卡、确认弹窗、Quiet 导出、欢迎页）时
        // 不再响应，避免按键穿透到下面的播放器或列表。
        if self.overlay.is_none()
            || self.settings_tab.is_some()
            || self.shortcuts_open
            || self.dialog.is_some()
            || self.quiet_dialog.is_some()
            || self.welcome.is_some()
        {
            return;
        }
        let standalone = self
            .overlay
            .as_ref()
            .and_then(|ov| ov.video.as_ref())
            .map(|v| v.standalone)
            .unwrap_or(false);
        // 页面用的是 KeyboardEvent.code（ArrowLeft/KeyF），这里先归一化成 GPUI 的写法，
        // 让两个入口共用同一套拦截规则（含文章内嵌视频的翻页/删除/复制）。
        let normalized = normalize_player_key(key);
        if standalone_blocks_key(standalone, &normalized, false) {
            return;
        }
        match normalized.as_str() {
            // 播放器页面转发 Space 的 keyup：长按期间必须让 GPUI 收到松手收口。
            "spaceup" => self.finish_space_hold(cx),
            "escape" => self.close_preview(),
            "space" => self.toggle_video_playback(cx),
            "left" => self.preview_step(-1, cx),
            "right" => self.preview_step(1, cx),
            "f" => self.toggle_video_muted(cx),
            // 播放中按 Ctrl/⌘+, ：open_settings 内部会先拆掉播放层，避免 WebView 盖住弹窗。
            "settings" => self.open_settings(ui::settings_modal::SettingsTab::Extension, cx),
            "shortcuts" => {
                // 与 `open_shortcuts` 同口径收层；这里拿不到 window，焦点交给根层即可。
                self.video_webview.destroy();
                self.shortcuts_open = true;
                self.shortcut_query.clear();
                self.popup = None;
                self.context_menu = None;
                self.tag_picker_open = false;
                self.folder_picker_open = false;
            }
            "delete" | "backspace" => self.delete_current_preview_item(cx),
            _ => {}
        }
    }

    /// 内嵌视频宿主同步：懒创建、跟随画面区域、遮挡立即隐藏暂停、空闲 30s 回收。
    fn sync_video_webview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (path, muted, show_video, playing) = match self.overlay.as_ref() {
            Some(ov) => match &ov.video {
                Some(video) => (
                    video.path.clone(),
                    video.muted,
                    !ov.closing && video.error.is_none(),
                    video.playing,
                ),
                None => {
                    self.video_webview.destroy();
                    return false;
                }
            },
            None => {
                self.video_webview.destroy();
                return false;
            }
        };
        let Some(path) = path else {
            return false;
        };
        // 探测文件总字节数并缓存挂载（路径变了才重新算）。
        let needs_mount = self
            .overlay
            .as_ref()
            .and_then(|ov| ov.video.as_ref())
            .and_then(|v| v.mount.as_ref())
            .map(|mount| mount.path != path)
            .unwrap_or(true);
        if needs_mount {
            let total = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_lowercase)
                .unwrap_or_else(|| "mp4".to_string());
            if total == 0 {
                if let Some(video) = self.overlay.as_mut().and_then(|ov| ov.video.as_mut()) {
                    video.error = Some("视频文件不可读或为空".to_string());
                }
                self.video_webview.destroy();
                return false;
            }
            let mount = std::sync::Arc::new(video_webview::VideoMount::new(
                path, ext, total, muted,
            ));
            if let Some(video) = self.overlay.as_mut().and_then(|ov| ov.video.as_mut()) {
                video.mount = Some(mount);
            }
        }
        let Some(mount) = self
            .overlay
            .as_ref()
            .and_then(|ov| ov.video.as_ref())
            .and_then(|v| v.mount.clone())
        else {
            return false;
        };
        #[cfg(target_os = "macos")]
        {
            if self.mac_video.is_none() {
                self.prepare_mac_video();
            }
            let wants = self.mac_video.as_ref().map(|p| p.wants_frames()).unwrap_or(false);
            if let Some(player) = self.mac_video.as_ref() {
                if let Some(video) = self.overlay.as_mut().and_then(|ov| ov.video.as_mut()) {
                    video.playing = player.is_playing();
                    video.position = player.position();
                    let duration = player.duration();
                    if duration > 0.0 {
                        video.duration = duration;
                    }
                }
            }
            // macOS 走 AVPlayer：有帧就继续请求下一帧，没帧就停，绝不落到 Windows 的宿主同步。
            return wants;
        }
        #[cfg(target_os = "windows")]
        {
        let (x, y, w, h, scale) = self.video_viewport.get();
        let bounds_valid = w > 24.0 && h > 24.0;
        let input = video_webview::VideoOcclusionInput {
            overlay_open: self.overlay.is_some(),
            overlay_closing: self.overlay.as_ref().map(|ov| ov.closing).unwrap_or(false),
            is_video: true,
            has_error: self
                .overlay
                .as_ref()
                .and_then(|ov| ov.video.as_ref())
                .map(|v| v.error.is_some())
                .unwrap_or(false),
            bounds_valid,
            settings: self.settings_tab.is_some(),
            shortcuts: self.shortcuts_open,
            dialog: self.dialog.is_some(),
            quiet_dialog: self.quiet_dialog.is_some(),
            welcome: self.welcome.is_some(),
            context_menu: self.context_menu.is_some(),
            popup: self.popup.is_some() || self.tag_picker_open || self.folder_picker_open,
            drag: self.drag_count > 0,
            notices: !self.notices.cards.is_empty(),
            reader: self.reader.is_some(),
        };
        let show = video_webview::should_show_video_webview(&input) && show_video;
        let request = video_webview::HostRequest {
            mount,
            rect: (x as f64, y as f64, w as f64, h as f64),
            scale,
            show,
            playing,
        };
        let actions = self.video_webview.sync(
            Some(request),
            self.video_events_tx.clone(),
            Instant::now(),
        );
        if self.video_webview.take_geometry_dirty() {
            // 尺寸/DPR 变了：立刻再排一帧，让子 WebView 与画面区同帧对齐。
            window.request_animation_frame();
        }
        #[cfg(target_os = "windows")]
        if let Some(job) = actions.create {
            let generation = job.generation;
            cx.spawn_in(
                window,
                async move |this: gpui_kit::WeakEntity<AppView>,
                            cx: &mut gpui_kit::AsyncWindowContext| {
                    let prepared = this.update_in(cx, |this, window, _cx| {
                        this.video_webview
                            .create_is_current(generation)
                            .then(|| crate::snapshot_webview::current_raw(window))
                            .flatten()
                    });
                    let Ok(Some(raw)) = prepared else {
                        return;
                    };
                    let built = crate::video_webview::create(raw, &job);
                    let _ = this.update(cx, |this, cx| {
                        match built {
                            Ok(live) => this.video_webview.install(generation, live),
                            Err(message) => {
                                // 创建失败要回到预览层，降级卡才会出现（否则永远黑屏）。
                                let current = this.video_webview.create_is_current(generation);
                                this.video_webview.fail(generation, message.clone());
                                if current {
                                    if let Some(video) = this
                                        .overlay
                                        .as_mut()
                                        .and_then(|ov| ov.video.as_mut())
                                    {
                                        video.error = Some(message);
                                        video.playing = false;
                                    }
                                }
                            }
                        }
                        cx.notify();
                    });
                },
            )
            .detach();
        }
        if self.video_webview.take_idle_wakeup() {
            cx.spawn(async move |this: gpui_kit::WeakEntity<AppView>, cx: &mut gpui_kit::AsyncApp| {
                let wait = video_webview::IDLE_REAP_AFTER + Duration::from_millis(500);
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| {
                    this.video_webview.reap_if_idle(Instant::now());
                    cx.notify();
                });
            })
            .detach();
        }
        actions.request_next_frame
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            false
        }
    }

    // ---------- 文章卡与阅读页 ----------

    /// 双击/回车入口：剪藏模式下打开右栏阅读（图片进全屏灯箱）；图库模式走大图预览。
    pub fn open_any(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.space == AppSpace::Clips {
            if let Some(it) = self.items.get(ix).cloned() {
                if it.kind == ItemKind::Article {
                    self.open_clip_in_pane(it.id, cx);
                } else {
                    self.open_preview_with_window(ix, window);
                }
            }
            return;
        }
        match self.items.get(ix).map(|it| it.kind) {
            Some(ItemKind::Article) => self.open_reader(ix),
            _ => self.open_preview_with_window(ix, window),
        }
    }

    pub fn request_article_meta(&mut self, id: &ItemId) {
        if self.article_meta.contains_key(id) || self.article_meta_pending.contains(id) {
            return;
        }
        self.article_meta_pending.insert(id.clone());
        self.bg.send(Job::ArticleMeta(id.clone()));
    }

    /// 渲染期间调用：返回缓存，未命中则触发后台加载。
    pub fn article_meta_for(&mut self, id: &ItemId) -> Option<ArticleMeta> {
        if let Some(meta) = self.article_meta.get(id) {
            return meta.clone();
        }
        self.request_article_meta(id);
        None
    }

    pub fn open_reader(&mut self, ix: usize) {
        let Some(summary) = self.items.get(ix) else {
            return;
        };
        if summary.kind != ItemKind::Article {
            return;
        }
        let id = summary.id.clone();
        let title = summary.title.clone();
        let meta = self.article_meta.get(&id).cloned().flatten();
        let mut st = ReaderState {
            id: id.clone(),
            title,
            author: meta.as_ref().and_then(|m| m.author.clone()),
            published_at: meta.as_ref().and_then(|m| m.published_at.clone()),
            source_url: meta.as_ref().and_then(|m| m.source_url.clone()),
            reading_min: meta.as_ref().map(|m| m.reading_min).unwrap_or(0),
            dir: meta.as_ref().and_then(|m| m.dir.clone()),
            cover: meta.as_ref().and_then(|m| m.cover.clone()),
            markdown: None,
            error: None,
            anim: Tween::new(0.0),
            closing: false,
        };
        st.anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, Instant::now());
        self.reader = Some(st);
        if meta.is_none() {
            self.request_article_meta(&id);
        }
        self.bg.send(Job::ArticleDoc(id));
    }

    pub fn close_reader(&mut self) {
        if let Some(rd) = &mut self.reader {
            rd.closing = true;
            let now = Instant::now();
            rd.anim.retarget(0.0, OVERLAY_OUT_MS, Curve::EaseIn, now);
        }
    }

    /// 来源行：站点 · 作者 · 日期（缺项跳过）。
    pub(crate) fn reader_source_line(&self) -> String {
        let Some(rd) = &self.reader else {
            return String::new();
        };
        let mut parts: Vec<String> = Vec::new();
        if let Some(site) = site_name(rd.source_url.as_deref()) {
            parts.push(site);
        }
        if let Some(author) = rd.author.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(author.to_string());
        }
        if let Some(date) = rd
            .published_at
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(date.to_string());
        }
        if rd.reading_min > 0 {
            parts.push(format!("{} 分钟", rd.reading_min));
        }
        parts.join(" · ")
    }

    /// 阅读页「复制」：text/plain（正文 Markdown，图片改绝对 file 路径）+ text/html。
    pub fn reader_copy(&mut self, cx: &mut Context<Self>) {
        let Some(rd) = &self.reader else {
            return;
        };
        let Some(markdown) = rd.markdown.clone() else {
            self.show_notice("正文还在加载，稍后再试".into());
            cx.notify();
            return;
        };
        let title = rd.title.clone();
        let source = self.reader_source_line();
        let dir = rd.dir.clone();
        let plain = match &dir {
            Some(dir) => absolutize_markdown_images(&markdown, dir),
            None => markdown.clone(),
        };
        let img_src = {
            let dir = dir.clone();
            move |dest: &str| match &dir {
                Some(dir) if !dest.contains("://") => clipboard::file_url(&dir.join(dest)),
                _ => dest.to_string(),
            }
        };
        let html = clipboard::render_html(&title, &source, &markdown, img_src);
        let dual = clipboard::write_text_and_html(&plain, &html);
        if !dual {
            cx.write_to_clipboard(ClipboardItem::new_string(plain));
            self.show_notice("已复制到剪贴板（Markdown）".into());
        } else {
            self.show_notice("已复制到剪贴板（Markdown + HTML）".into());
        }
        cx.notify();
    }

    /// 导出本地 Quiet `.xml` + `.assets/` 文件（无 CLI 时的兜底方式）。
    pub fn export_quiet_xml_file(&mut self, id: ItemId, cx: &mut Context<Self>) {
        self.flush_highlight_note(cx);
        let title = self
            .clip_reader
            .as_ref()
            .filter(|c| c.id == id)
            .and_then(|c| c.item.as_ref())
            .map(|i| i.title.clone())
            .or_else(|| {
                self.reader
                    .as_ref()
                    .filter(|r| r.id == id)
                    .map(|r| r.title.clone())
            })
            .or_else(|| {
                self.items
                    .iter()
                    .find(|i| i.id == id)
                    .map(|i| i.title.clone())
            })
            .unwrap_or_else(|| "article".into());
        let default_name = format!("{}.xml", clipboard::slugify(&title));
        cx.spawn(async move |this, cx| {
            let Some(handle) = rfd::AsyncFileDialog::new()
                .set_title("导出 Quiet XML")
                .set_file_name(&default_name)
                .add_filter("Quiet XML", &["xml"])
                .save_file()
                .await
            else {
                return;
            };
            let dest = handle.path().to_path_buf();
            let _ = this.update(cx, |this, cx| {
                this.bg.send(Job::QuietExport {
                    id: id.clone(),
                    dest,
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// 阅读页「导出到 Quiet」：直接打开新版导出弹窗，不再绕过它走丢批注的 `.xml` 旧流程。
    pub fn reader_export_quiet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rd) = &self.reader else {
            return;
        };
        let id = rd.id.clone();
        self.open_quiet_export_dialog(vec![id], window, cx);
    }

    pub fn open_popup(&mut self, kind: PopupKind, anchor_left: bool) {
        self.context_menu = None;
        self.popup = Some(kind);
        self.popup_anchor_left = anchor_left;
        // 弹层展开时收起所有悬停说明与悬停底色，避免气泡压住菜单首项。
        self.hover_intent.reset();
        for value in self.hover.values_mut() {
            value.0 = 0.0;
            value.1 = 0.0;
        }
        let now = Instant::now();
        self.popup_anim.jump(0.0);
        self.popup_anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, now);
    }

    pub fn close_popup(&mut self) {
        let now = Instant::now();
        self.popup_anim
            .retarget(0.0, OVERLAY_OUT_MS, Curve::EaseIn, now);
    }

    pub fn nav_name(&self) -> String {
        match &self.nav {
            NavSel::All => "全部".into(),
            NavSel::Unread => "未读".into(),
            NavSel::Inbox => "收件箱".into(),
            NavSel::Archived => "归档".into(),
            NavSel::Favorites => "星标".into(),
            NavSel::Highlighted => "标注".into(),
            NavSel::Uncategorized => "未分类".into(),
            NavSel::Untagged => "未标签".into(),
            NavSel::Tag(t) => format!("#{t}"),
            NavSel::Folder(id) => self
                .folders
                .iter()
                .find(|f| &f.id == id)
                .map(|f| f.name.clone())
                .unwrap_or_else(|| "文件夹".into()),
            NavSel::Trash => "回收站".into(),
        }
    }

    /// 仅关闭搜索输入浮层、失焦回画廊，保留当前搜索词与匹配结果！
    pub fn dismiss_search_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_dirty_at.take().is_some() {
            self.hist_push();
        }
        self.search_open = false;
        self.search_focused = false;
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    /// 彻底清空搜索词并重新查询。
    pub fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = false;
        self.search_focused = false;
        self.search_dirty_at = None;
        self.break_view_motion();
        let had = !self.search_text.trim().is_empty();
        self.search_text.clear();
        let input = self.search.clone();
        input.update(cx, |state, cx| state.set_value("", window, cx));
        if had {
            self.request_query(true);
            self.hist_push();
        }
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    pub fn clear_all_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.break_view_motion();
        self.filter_colors.clear();
        self.filter_exts.clear();
        self.filter_tags.clear();
        self.filter_uncategorized = false;
        self.filter_untagged = false;
        self.media_kind_filter = None;
        self.search_text.clear();
        self.search_open = false;
        self.search_focused = false;
        let input = self.search.clone();
        input.update(cx, |state, cx| state.set_value("", window, cx));
        self.request_query(true);
        self.hist_push();
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    pub fn set_nav(&mut self, nav: NavSel, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_preview_immediately();
        self.hovered_gallery_item = None;
        self.context_menu = None;
        self.break_view_motion();
        // 旧版保存的「未分类 / 未标签」导航：安全回退到「全部」并自动勾选对应筛选。
        let (nav, legacy_uncategorized, legacy_untagged) = nav.normalize_legacy();
        // 整理状态筛选只在「全部」下生效；切去其他导航时清掉，避免出现无法清除的空列表。
        if nav != NavSel::All {
            self.filter_uncategorized = false;
            self.filter_untagged = false;
        }
        if legacy_uncategorized {
            self.filter_uncategorized = true;
        }
        if legacy_untagged {
            self.filter_untagged = true;
        }
        self.nav = nav;
        self.reset_scroll_pending = true;
        self.request_query(true);
        self.hist_push();
        self.restart_view_fade();
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    pub fn hist_push(&mut self) {
        let snap = NavSnap {
            nav: self.nav.clone(),
            text: self.search_text.clone(),
            sort: self.sort,
            colors: self.filter_colors.clone(),
            exts: self.filter_exts.clone(),
            tags: self.filter_tags.clone(),
            uncategorized: self.filter_uncategorized,
            untagged: self.filter_untagged,
            media: self.media_kind_filter,
        };
        if self.hist_ix < self.hist.len() {
            self.hist.truncate(self.hist_ix);
        }
        if let Some(last) = self.hist.last() {
            if last.nav == snap.nav
                && last.text == snap.text
                && last.sort == snap.sort
                && last.colors == snap.colors
                && last.exts == snap.exts
                && last.tags == snap.tags
                && last.uncategorized == snap.uncategorized
                && last.untagged == snap.untagged
                && last.media == snap.media
            {
                return;
            }
        }
        self.hist.push(snap);
        if self.hist.len() > 50 {
            self.hist.remove(0);
        }
        self.hist_ix = self.hist.len();
    }

    pub fn can_go_back(&self) -> bool {
        self.hist_ix > 1
    }

    pub fn can_go_forward(&self) -> bool {
        self.hist_ix < self.hist.len()
    }

    fn hist_apply(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snap) = self.hist.get(ix).cloned() else {
            return;
        };
        self.break_view_motion();
        // 历史快照也可能来自升级前：旧导航同样安全回退到「全部」。
        let (nav, legacy_uncategorized, legacy_untagged) = snap.nav.normalize_legacy();
        self.nav = nav;
        self.search_text = snap.text.clone();
        self.sort = snap.sort;
        self.filter_colors = snap.colors;
        self.filter_exts = snap.exts;
        self.filter_tags = snap.tags;
        self.filter_uncategorized = snap.uncategorized || legacy_uncategorized;
        self.filter_untagged = snap.untagged || legacy_untagged;
        if self.nav != NavSel::All {
            self.filter_uncategorized = false;
            self.filter_untagged = false;
        }
        self.media_kind_filter = snap.media;
        let text = snap.text.clone();
        self.search
            .clone()
            .update(cx, |state, cx| state.set_value(text, window, cx));
        self.hist_ix = ix + 1;
        self.reset_scroll_pending = true;
        self.request_query(true);
        self.restart_view_fade();
        cx.notify();
    }

    pub fn hist_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_go_back() {
            self.hist_apply(self.hist_ix - 2, window, cx);
        }
    }

    pub fn hist_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_go_forward() {
            self.hist_apply(self.hist_ix, window, cx);
        }
    }

    pub fn restart_view_fade(&mut self) {
        let now = Instant::now();
        self.view_fade.jump(0.0);
        self.view_fade
            .retarget(1.0, FADE_IN_MS, Curve::EaseOut, now);
    }

    pub fn set_hover_target(&mut self, key: &str, target: f32) {
        let entry = self
            .hover
            .entry(key.to_string())
            .or_insert((0.0f32, 0.0f32));
        entry.1 = target;
    }

    pub fn hover_value(&self, key: &str) -> f32 {
        self.hover.get(key).map(|(v, _)| *v).unwrap_or(0.0)
    }

    pub fn set_theme_pref(&mut self, pref: ThemePref, cx: &mut Context<Self>) {
        if self.theme_pref == pref {
            return;
        }
        self.theme_pref = pref;
        apply_theme(self.theme_pref, cx);
        self.palette = resolve_palette(self.theme_pref, cx);
        self.sync_clip_highlights(cx);
        self.save_preferences();
        cx.notify();
    }

    // ---------- 设置：透明玻璃 / 命令行 / 软件更新 ----------

    /// 「透明玻璃效果」开关：同步全局玻璃标记、主题根底与窗口背景外观。
    pub fn set_translucent_glass(
        &mut self,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings.translucent_glass == on {
            return;
        }
        self.settings.translucent_glass = on;
        crate::palette::set_translucent_glass(on);
        self.native_glass
            .sync(0.0, self.palette.is_dark, window.is_fullscreen(), window);
        apply_theme(self.theme_pref, cx);
        self.palette = resolve_palette(self.theme_pref, cx);
        let platform_glass = crate::palette::platform_glass_supported();
        if !platform_glass {
            // 平台不支持原生玻璃：始终纯净底色，窗口外观无需切换。
        } else if on {
            // macOS 原生液态玻璃用 Transparent；旧版 macOS 与 Windows 11 22H2+ 用 Blurred。
            window.set_background_appearance(if cfg!(target_os = "macos")
                && crate::native_glass::supported()
            {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Blurred
            });
        } else {
            window.set_background_appearance(WindowBackgroundAppearance::Opaque);
        }
        self.save_preferences();
        if !platform_glass {
            self.show_notice("已保存透明玻璃偏好（当前系统使用纯净底色）".into());
        } else {
            self.show_notice(if on {
                "已开启透明玻璃效果".into()
            } else {
                "已关闭透明玻璃效果，窗口使用纯净底色".into()
            });
        }
        cx.notify();
    }

    /// 命令行工具总开关：写入 `cli_enabled`，`fullfold-cli` 读同一份设置。
    pub fn set_cli_enabled(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.cli_enabled = on;
        self.save_preferences();
        self.show_notice(if on {
            "命令行工具已开启，fullfold-cli 现在可用".into()
        } else {
            "命令行工具已关闭，fullfold-cli 将返回退出码 5".into()
        });
        cx.notify();
    }

    pub fn set_auto_check_updates(&mut self, on: bool, cx: &mut Context<Self>) {
        // 开发版固定关闭自动更新：设置页已置灰，这里是防绕过兜底。
        if on && crate::edition::current().is_dev() {
            return;
        }
        self.settings.auto_check_updates = on;
        self.save_preferences();
        cx.notify();
    }

    /// 启动时自动检查：开发版永远跳过；性能基准模式 / 关闭开关 / 10 分钟防抖未到期也跳过。
    pub fn schedule_auto_update_check(&mut self, cx: &mut Context<Self>) {
        if self.perf_on
            || update::perf_mode()
            || !crate::edition::current().auto_update_enabled(self.settings.auto_check_updates)
        {
            return;
        }
        if !update::auto_check_due(self.settings.update_checked_at) {
            return;
        }
        self.check_updates(false, cx);
    }

    /// 后台检查更新。`manual` 为 true 时失败原因会显示在设置页，否则静默降级。
    pub fn check_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        // 开发版不参与应用内更新：正式版安装包会覆盖本机开发版，也容易误报「有新版本」。
        if crate::edition::current().is_dev() {
            if manual {
                self.show_notice(crate::edition::DEV_UPDATE_DISABLED.into());
                cx.notify();
            }
            return;
        }
        if matches!(
            self.update_state,
            update::State::Checking | update::State::Downloading(_)
        ) {
            return;
        }
        let Some(target) = update::Target::current() else {
            // 自动检查遇到不支持的平台保持 Idle，不打扰；仅手动检查给出原因。
            if manual {
                self.update_state = update::State::Failed("当前平台暂不支持自动更新".into());
                cx.notify();
            }
            return;
        };
        self.update_state = update::State::Checking;
        self.settings.update_checked_at = Some(update::now_secs());
        self.save_preferences();
        cx.notify();

        let api = update::api_url();
        let current = env!("CARGO_PKG_VERSION").to_string();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(update::check(&api, &current, target));
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.update_state = match result {
                    Ok(Some(offer)) => {
                        this.update_pill_dismissed = false;
                        update::State::Available(offer)
                    }
                    Ok(None) => update::State::Current,
                    Err(e) => {
                        if manual {
                            update::State::Failed(e)
                        } else {
                            update::State::Idle
                        }
                    }
                };
                // 自动化 / 截图专用：发现新版后直接开始下载（真实用户仍需点按钮）。
                if matches!(this.update_state, update::State::Available(_))
                    && std::env::var_os("FULLFOLD_UPDATE_AUTODOWNLOAD").is_some()
                {
                    this.download_update(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 后台下载安装包并按 `SHA256SUMS.txt` 校验，校验失败自动删除损坏文件。
    pub fn download_update(&mut self, cx: &mut Context<Self>) {
        let update::State::Available(offer) = self.update_state.clone() else {
            return;
        };
        self.update_state = update::State::Downloading(offer.clone());
        cx.notify();
        let dir = update::download_dir();
        let job = offer.clone();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(update::download(&job, &dir));
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.update_state = match result {
                    Ok(path) => {
                        this.update_pill_dismissed = false;
                        update::State::Ready {
                            version: offer.version.clone(),
                            path,
                        }
                    }
                    Err(e) => update::State::Failed(e),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// 阅读区当前是否处于「网页快照」显示模式（剪藏空间 + 文章 + 有离线快照 + 快照视图）。
    fn is_snapshot_mode(&self) -> bool {
        let Some(clip) = self.clip_reader.as_ref() else {
            return false;
        };
        self.space == AppSpace::Clips
            && clip.view_mode == ui::reader_pane::ReaderViewMode::Snapshot
            && clip.snapshot.is_some()
            && clip
                .item
                .as_ref()
                .is_some_and(|i| i.kind == ItemKind::Article)
    }

    /// 主窗口温和更新提示（发现新版 / 下载中 / 已就绪）。
    fn render_update_pill(&mut self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        if self.update_pill_dismissed {
            return None;
        }
        let in_snapshot = self.is_snapshot_mode();
        // 网页快照全屏专注模式下不显示更新胶囊，避免打扰阅读或遮挡原生快照。
        if in_snapshot && self.clip_focus_mode {
            return None;
        }
        let p = self.palette;
        let (text, dot) = match &self.update_state {
            update::State::Available(offer) => (
                format!("发现新版本 v{}", offer.version),
                hsla(210. / 360., 0.9, 0.58, 1.),
            ),
            update::State::Downloading(offer) => (
                format!("正在下载 v{}…", offer.version),
                hsla(210. / 360., 0.9, 0.58, 1.),
            ),
            update::State::Ready { version, .. } => (
                format!("v{version} 已下载"),
                hsla(142. / 360., 0.65, 0.45, 1.),
            ),
            _ => return None,
        };
        let hover = self.hover_value("update:pill");
        let mut pill = div()
            .id("update:pill")
            .absolute()
            .h(px(28.))
            .px(px(11.))
            .rounded(px(14.))
            .bg(crate::palette::mix(p.raised, p.canvas, hover * 0.5))
            .border_1()
            .border_color(p.border)
            .shadow(ui::widgets::pill_shadow(p.is_dark))
            .flex()
            .items_center()
            .gap(px(4.));
        if in_snapshot {
            // 网页快照模式：放在左侧栏/中栏左下角（底部 44px 栏之上），完全避开右侧快照区。
            pill = pill.bottom(px(52.)).left(px(14.));
        } else {
            // 右下角安全区：避开顶栏按钮与阅读器底部工具条（BOTTOM_SAFE_H = 72）。
            pill = pill.bottom(px(84.)).right(px(18.));
        }
        Some(
            pill
                // 卡体与关闭按钮是并列的两个点击区，避免 `×` 触发整卡跳转。
                .child(
                    h_flex()
                        .id("update:pill:open")
                        .items_center()
                        .gap(px(7.))
                        .h_full()
                        .cursor_pointer()
                        .child(div().w(px(7.)).h(px(7.)).rounded(px(4.)).bg(dot))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_secondary)
                                .child(text),
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.open_settings(ui::settings_modal::SettingsTab::General, cx);
                        })),
                )
                .child(
                    div()
                        .id("update:pill:close")
                        .w(px(16.))
                        .h(px(16.))
                        .rounded(px(8.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(ui::widgets::icon_el(IconName::X, 9., p.text_tertiary))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.update_pill_dismissed = true;
                            cx.notify();
                        })),
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("update:pill", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    pub fn reset_pane_widths(&mut self, cx: &mut Context<Self>) {
        self.sidebar_w = SIDEBAR_W;
        self.clip_feed_w = CLIP_FEED_W;
        if !self.sidebar_collapsed {
            self.sidebar_spring.snap(self.sidebar_w);
        }
        self.sync_layout();
        self.save_preferences();
        self.show_notice("已恢复默认分栏宽度".into());
        cx.notify();
    }

    pub fn cycle_theme(&mut self, cx: &mut Context<Self>) {
        let next = match self.theme_pref {
            ThemePref::Light => ThemePref::Dark,
            ThemePref::Dark => ThemePref::System,
            ThemePref::System => ThemePref::Light,
        };
        self.set_theme_pref(next, cx);
    }

    pub fn thumb_for(&mut self, id: &str, px: u32) -> Option<PathBuf> {
        if let Some(p) = self.thumbs.get(id, px) {
            return Some(p);
        }
        let key = (id.to_string(), px);
        if !self.thumbs.pending.contains(&key) && !self.thumbs.failed.contains(&key) {
            self.thumbs.pending.insert(key);
            self.bg.send(Job::Thumb {
                id: id.to_string(),
                px,
            });
        }
        None
    }

    // ---------- 布局 ----------

    pub fn clip_cover_h(avail_w: f32) -> f32 {
        (avail_w * 0.40).clamp(108.0, 152.0).round()
    }

    pub fn clip_card_height(item: &ItemSummary, avail_w: f32) -> f32 {
        if item.has_cover {
            Self::clip_cover_h(avail_w) + 64.0
        } else if item
            .excerpt
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
        {
            92.0
        } else {
            60.0
        }
    }

    fn sync_layout(&mut self) {
        let is_clips = self.space == AppSpace::Clips;
        let window_width = self.viewport_w;
        let sb = self.sidebar_spring.value.max(0.0);
        let insp = if is_clips {
            0.0
        } else {
            self.inspector_spring.value.max(0.0)
        };
        let content_w = if is_clips {
            if self.clip_focus_mode {
                0.0
            } else {
                // macOS 收起侧栏时，红绿灯 + 展开钮 + 标题 + 按钮组需要至少 300px 防裁切
                let min_feed = if cfg!(target_os = "macos") && self.sidebar_collapsed {
                    300.0
                } else {
                    CLIP_FEED_MIN_W
                };
                let max_feed = (window_width - sb - 380.0).max(min_feed);
                self.clip_feed_w
                    .clamp(min_feed, CLIP_FEED_MAX_W.min(max_feed))
            }
        } else {
            (window_width - sb - insp).max(240.0)
        };
        let pad_x = if is_clips { CLIP_PAD_X } else { GRID_PAD_X };
        let edge = if is_clips { CLIP_CARD_EDGE_GUTTER } else { 0.0 };
        let avail = (content_w - pad_x * 2.0 - edge).max(160.0);
        let mode = if is_clips {
            3u8
        } else {
            match self.view_mode {
                ViewMode::Waterfall => 0u8,
                ViewMode::Rows => 1u8,
                ViewMode::List => 2u8,
            }
        };
        let gap = GRID_GAP;
        let target_w = self.tile_scale.clamp(140.0, 360.0);
        let cols = if mode >= 2 {
            1
        } else {
            let ideal = ((avail + gap) / (target_w + gap)).round() as usize;
            let max_by_min_w = ((avail + gap) / (135.0 + gap)).floor().max(1.0) as usize;
            ideal.min(max_by_min_w).clamp(2, 9)
        };
        self.content_w = content_w;
        let banner = self.has_top_banner();
        let sig = (mode, cols, self.items.len(), (avail * 2.0) as u32, banner);
        if sig != self.layout_sig {
            self.layout_sig = sig;
            self.cols = cols;
            self.avail_w = avail;
            self.tile_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(110.0);
            self.rebuild_rows();
            if self.reset_scroll_pending {
                self.list_handle.scroll_to_item(0, ScrollStrategy::Top);
                self.reset_scroll_pending = false;
            }
        }
    }

    pub fn tile_h(&self, s: &ItemSummary) -> f32 {
        let aspect = s.width.max(1) as f32 / s.height.max(1) as f32;
        (self.tile_w / aspect.max(0.06)).round().clamp(84.0, 1200.0)
    }

    fn rebuild_rows(&mut self) {
        let n = self.items.len();
        let gap = GRID_GAP;
        let top_h = TOP_SAFE_H
            + if self.has_top_banner() {
                TOP_BANNER_EXTRA_H
            } else {
                0.0
            };
        let mut rows = Vec::new();
        if self.space == AppSpace::Clips {
            let clips_top_h = if self.has_top_banner() { 94.0 } else { 54.0 };
            rows.push(size(px(self.avail_w), px(clips_top_h)));
            for item in self.items.iter() {
                let h = Self::clip_card_height(item, self.avail_w) + CLIP_CARD_GAP;
                rows.push(size(px(self.avail_w), px(h)));
            }
            rows.push(size(px(self.avail_w), px(16.0)));
            self.mason = Rc::new(Vec::new());
            self.mason_bands = Rc::new(Vec::new());
            self.mason_h = 0.0;
            self.rows = Rc::new(rows);
            return;
        }
        match self.view_mode {
            ViewMode::List => {
                rows.push(size(px(self.avail_w), px(top_h)));
                for _ in 0..n {
                    rows.push(size(px(self.avail_w), px(48.0)));
                }
                rows.push(size(px(self.avail_w), px(BOTTOM_SAFE_H)));
                self.mason = Rc::new(Vec::new());
                self.mason_bands = Rc::new(Vec::new());
                self.mason_h = 0.0;
            }
            ViewMode::Rows => {
                let row_tile_h = (self.tile_scale * 0.84).clamp(130.0, 260.0).round();
                rows.push(size(px(self.avail_w), px(top_h)));
                let rc = n.div_ceil(self.cols.max(1));
                for _ in 0..rc {
                    rows.push(size(px(self.avail_w), px(row_tile_h + gap)));
                }
                rows.push(size(px(self.avail_w), px(BOTTOM_SAFE_H)));
                self.mason = Rc::new(Vec::new());
                self.mason_bands = Rc::new(Vec::new());
                self.mason_h = 0.0;
            }
            ViewMode::Waterfall => {
                let cols = self.cols.max(1);
                let mut heights = vec![top_h; cols];
                let mut cards: Vec<CardPos> = Vec::with_capacity(n);
                for (ix, item) in self.items.iter().enumerate() {
                    let mut c = 0usize;
                    for k in 1..cols {
                        if heights[k] < heights[c] {
                            c = k;
                        }
                    }
                    let h = self.tile_h(item);
                    cards.push(CardPos {
                        ix,
                        x: c as f32 * (self.tile_w + gap),
                        y: heights[c],
                        h,
                    });
                    heights[c] += h + gap;
                }
                let total = heights.iter().cloned().fold(top_h, f32::max) + BOTTOM_SAFE_H;
                let count = ((total / MASONRY_BAND).ceil() as usize).max(1);
                let mut bands: Vec<Vec<CardPos>> = vec![Vec::new(); count];
                for card in &cards {
                    let b = ((card.y / MASONRY_BAND).floor() as usize).min(count - 1);
                    bands[b].push(*card);
                }
                self.mason_h = total;
                self.mason = Rc::new(cards);
                self.mason_bands = Rc::new(bands);
                for i in 0..count {
                    let h = if i + 1 == count {
                        (total - i as f32 * MASONRY_BAND).max(1.0)
                    } else {
                        MASONRY_BAND
                    };
                    rows.push(size(px(self.avail_w), px(h)));
                }
            }
        }
        self.rows = Rc::new(rows);
    }

    // ---------- 每帧动画与后台轮询 ----------

    /// 统一遮挡判定：任何浮层/弹窗/提示出现时都必须立刻隐藏内嵌快照，
    /// 关闭后自动恢复，避免 WebView 原生子窗口穿透到弹窗之上。
    pub(crate) fn should_show_webview(&self) -> bool {
        let clip = self.clip_reader.as_ref();
        let mode_snapshot = clip
            .map(|c| c.view_mode == ui::reader_pane::ReaderViewMode::Snapshot)
            .unwrap_or(false);
        let item = clip.and_then(|c| c.item.as_ref());
        // 切条目期间会保留上一篇的展示：只要还有可展示内容，就不能因为 loading
        // 把内嵌快照藏掉，否则旧快照会闪一帧空白。
        let loading = clip
            .map(|c| c.loading && c.item.is_none())
            .unwrap_or(true);
        let has_error = clip.map(|c| c.error.is_some()).unwrap_or(false);
        let has_snapshot = clip.map(|c| c.snapshot.is_some()).unwrap_or(false);
        let is_article = item
            .map(|i| i.kind == ItemKind::Article)
            .unwrap_or(false);
        let update_pill_active = !self.update_pill_dismissed
            && matches!(
                self.update_state,
                update::State::Available(_)
                    | update::State::Downloading(_)
                    | update::State::Ready { .. }
            );
        let typography = clip.map(|c| c.typography_open).unwrap_or(false);
        let hover_tip = crate::snapshot_webview::should_render_reader_hover_tip(
            mode_snapshot,
            typography,
            self.popup.is_some(),
        ) && self.hover_intent.open_key().is_some();
        let update_pill = crate::snapshot_webview::update_pill_overlaps_snapshot(
            update_pill_active,
            mode_snapshot,
            self.clip_focus_mode,
        );
        let input = crate::snapshot_webview::OcclusionInput {
            space_clips: self.space == AppSpace::Clips,
            mode_snapshot,
            loading,
            has_error,
            has_snapshot,
            is_article,
            welcome: self.welcome.is_some(),
            settings: self.settings_tab.is_some(),
            shortcuts: self.shortcuts_open,
            quiet_dialog: self.quiet_dialog.is_some(),
            dialog: self.dialog.is_some(),
            overlay: self.overlay.is_some(),
            reader: self.reader.is_some(),
            drag: self.drag_count > 0,
            context_menu: self.context_menu.is_some(),
            popup: self.popup.is_some(),
            inspector: self.inspector_spring.value > 0.5,
            typography,
            bottom_folder: clip.map(|c| c.bottom_folder_open).unwrap_or(false),
            notices: !self.notices.cards.is_empty(),
            hover_tip,
            update_pill,
            selection_popover: clip
                .map(|c| {
                    c.view_mode == ui::reader_pane::ReaderViewMode::Clean
                        && (c.pending_sel.is_some() || c.sel_popover_pos.is_some())
                })
                .unwrap_or(false),
        };
        crate::snapshot_webview::should_show_webview(&input)
    }

    /// 把阅读区当前状态推给内嵌快照宿主：懒创建、跟随 bounds、遮挡冻结/隐藏、销毁。
    /// 返回是否需要紧接着请求下一帧动画（用于「先画 1 帧冻结图，再隐藏 WebView」的无缝切换）。
    fn sync_snapshot_webview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let clip = self.clip_reader.as_ref();
        let item = clip.and_then(|c| c.item.clone());
        let item_article = item
            .as_ref()
            .map(|i| i.kind == ItemKind::Article)
            .unwrap_or(false);
        // 挂载根就是条目目录里的 `files/`（阅读器加载时已缓存到 clip.dir）。
        let background = clip
            .and_then(|c| c.dir.as_ref())
            .map(|dir| dir.join("files"))
            .filter(|files| files.is_dir())
            .unwrap_or_default();
        let (x, y, w, h, scale) = self.snapshot_webview.viewport_sink().get();
        let mode_snapshot = clip
            .map(|c| c.view_mode == ui::reader_pane::ReaderViewMode::Snapshot)
            .unwrap_or(false);
        let has_snapshot = clip.map(|c| c.snapshot.is_some()).unwrap_or(false);

        // 没有快照 / 非文章 / 未打开阅读器 / 离开剪藏空间：立即销毁子进程。
        let destroy = !(self.space == AppSpace::Clips
            && item_article
            && has_snapshot
            && self.clip_reader.is_some());
        let frame = crate::snapshot_webview::SnapshotFrame {
            mode_snapshot,
            occluded: !self.should_show_webview(),
            destroy: destroy || background.as_os_str().is_empty(),
            // 与 files_root 同源：都以正在展示的条目为准，切条目过渡期不会拿
            // 新 item_id 配旧 files_root。
            item_id: item.as_ref().map(|i| i.id.clone()).unwrap_or_default(),
            files_root: background,
            origin: (x as f64, y as f64),
            size: (w as f64, h as f64),
            scale: if scale > 0.0 { scale } else { 1.0 },
        };
        let actions = self.snapshot_webview.sync(&frame);
        if let Some(job) = actions.create {
            let generation = job.generation;
            // 关键：`build_as_child` 必须在 update 之外执行（Windows 会泵送消息）。
            // `spawn_in` 拿到的窗口上下文可以在创建前再次确认窗口仍然存活。
            cx.spawn_in(
                window,
                async move |this: gpui_kit::WeakEntity<AppView>,
                            cx: &mut gpui_kit::AsyncWindowContext| {
                    // 1) 创建前最后确认：宿主仍要这次创建，且窗口还在（句柄现取，避免悬垂）。
                    let prepared = this.update_in(cx, |this, window, _cx| {
                        this.snapshot_webview
                            .create_is_current(generation, &job.item_id)
                            .then(|| crate::snapshot_webview::current_raw(window))
                            .flatten()
                    });
                    let Ok(Some(raw)) = prepared else {
                        return;
                    };
                    // 2) 原生创建在 update 之外进行。
                    let built = crate::snapshot_webview::create(raw, &job);
                    // 3) 代际不一致的晚到结果会被宿主安全丢弃。
                    let _ = this.update(cx, |this, cx| {
                        match built {
                            Ok(live) => this
                                .snapshot_webview
                                .install(generation, live, &job.item_id),
                            Err(err) => this.snapshot_webview.fail(generation, err),
                        }
                        cx.notify();
                    });
                },
            )
            .detach();
        }
        if let Some(freeze_job) = actions.freeze {
            let generation = freeze_job.generation;
            let item_id = freeze_job.item_id;
            let timeout_tx = freeze_job.timeout_tx;
            let rx = freeze_job.rx;
            // 超时兜底：哪怕 WKWebView 回调异常延迟，120ms 内也必定隐藏 WebView 让出前台给弹窗。
            cx.spawn(async move |_this, cx: &mut gpui_kit::AsyncApp| {
                cx.background_executor()
                    .timer(crate::snapshot_webview::FREEZE_CAPTURE_TIMEOUT)
                    .await;
                let _ = timeout_tx.try_send(crate::snapshot_webview::FreezeOutcome::TimedOut);
            })
            .detach();
            // 注意：绝不能在异步回调中调用 `window.request_animation_frame()`（`rendered_entity_stack` 为空会 panic）；
            // 只需 `cx.notify()` 唤醒下一次 `AppView::render -> tick_animations -> sync_snapshot_webview`。
            cx.spawn(
                async move |this: gpui_kit::WeakEntity<AppView>, cx: &mut gpui_kit::AsyncApp| {
                    let outcome = rx
                        .recv()
                        .await
                        .unwrap_or(crate::snapshot_webview::FreezeOutcome::TimedOut);
                    let _ = this.update(cx, |this, cx| {
                        if this
                            .snapshot_webview
                            .finish_freeze(generation, &item_id, outcome)
                        {
                            cx.notify();
                        }
                    });
                },
            )
            .detach();
        }
        // 切回「纯净阅读」后界面静止就不再出帧，这里补一次 30 秒后的回收唤醒，
        // 保证隐藏的空闲 WebView 一定会被子进程回收，而不是等下一次交互。
        if self.snapshot_webview.take_reap_wakeup() {
            cx.spawn(async move |this: gpui_kit::WeakEntity<AppView>, cx: &mut gpui_kit::AsyncApp| {
                let wait = crate::snapshot_webview::IDLE_REAP_AFTER + Duration::from_millis(500);
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| {
                    this.snapshot_webview.maybe_reap_idle(Instant::now());
                    cx.notify();
                });
            })
            .detach();
        }
        actions.request_next_frame
    }

    fn tick_animations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pump_bg(window, cx);

        let now = Instant::now();
        // 弹簧动画用夹紧后的 dt，避免后台恢复时一次跳太远；性能打点记录未夹紧的真实帧间隔。
        let raw_dt = (now - self.last_frame).as_secs_f32();
        let dt = raw_dt.clamp(0.0, 0.05);
        self.last_frame = now;
        let mut active = false;

        // 窗口尺寸变化后冻结帧会拉伸错位：立即退役，改用单层降级遮罩。
        if let Some(backdrop) = &self.quicklook_backdrop {
            let stale = (backdrop.viewport_w - self.viewport_w).abs() >= 1.0
                || (backdrop.viewport_h - self.viewport_h).abs() >= 1.0;
            if stale {
                self.clear_quicklook_backdrop();
                active = true;
            }
        }

        if !cx.has_active_drag() {
            self.drag_count = 0;
        }

        active |= self.sidebar_spring.step(dt);
        active |= self.inspector_spring.step(dt);
        active |= self.roll_total.step(dt);

        // 025：悬停意图帧时钟。等待 500ms 期间保持帧推进，到点自动弹出；
        // 相邻切换/关闭由指针事件即时完成，不阻塞主线程。
        self.hover_intent.tick(now);
        if self.hover_intent.pending() {
            active = true;
        }
        // 016：Toast 倒计时与通知卡入场淡入需要帧；静止后自动停帧。
        if self.notices.tick(now) {
            active = true;
        }
        // 撤销数据严格绑定当前 Undo Toast：悬停暂停多久都有效，Toast 被覆盖/
        // 过期/撤销后立即清理，不再使用独立墙钟清空。
        if !self.notices.undo_active() {
            self.undo_trash = None;
            self.undo_status = None;
        }

        // 搜索历史防抖（停顿 450ms 记录一次历史，避免击键污染）
        if let Some(dirty_at) = self.search_dirty_at {
            if dirty_at.elapsed() >= Duration::from_millis(450) {
                self.search_dirty_at = None;
                self.hist_push();
            } else {
                active = true;
            }
        }

        let mut dialog_closed = false;
        if let Some(d) = &mut self.dialog {
            active |= d.anim.step(dt);
            if d.closing && d.anim.value < 0.02 {
                self.dialog = None;
                dialog_closed = true;
            }
        }
        // 确认弹窗的焦点在弹窗壳上；关掉后把键盘焦点还给网格，避免后续快捷键失灵。
        if dialog_closed {
            self.grid_focus.focus(window, cx);
        }
        if let Some(w) = &mut self.welcome {
            active |= w.anim.step(dt);
            if w.closing && w.anim.value < 0.02 {
                self.welcome = None;
            }
        }

        let mut done = Vec::new();
        for (k, (v, t)) in self.hover.iter_mut() {
            *v = approach(*v, *t, dt, HOVER_MS);
            if (*v - *t).abs() > 0.002 {
                active = true;
            } else if *t == 0.0 {
                done.push(k.clone());
            }
        }
        for k in done {
            self.hover.remove(&k);
        }

        if !self.thumb_fade.is_empty() {
            let mut finished = Vec::new();
            for (id, p) in self.thumb_fade.iter_mut() {
                *p = (*p + dt / (FADE_IN_MS / 1000.0)).min(1.0);
                active = true;
                if *p >= 1.0 {
                    finished.push(id.clone());
                }
            }
            for id in finished {
                self.thumb_fade.remove(&id);
                self.thumb_faded.insert(id);
            }
        }

        if !self.view_fade.done(now) {
            active = true;
        }
        if self.popup.is_some() {
            if !self.popup_anim.done(now) {
                active = true;
            } else if self.popup_anim.value(now) <= 0.001 {
                self.popup = None;
            }
        }
        let mut overlay_closed_at = None;
        if let Some(ov) = &mut self.overlay {
            if !ov.anim.done(now) {
                active = true;
            } else if ov.closing {
                overlay_closed_at = Some(ov.index);
            }
        }
        if let Some(idx) = overlay_closed_at {
            self.overlay = None;
            self.clear_quicklook_backdrop();
            self.release_preview_image(idx);
        }
        if let Some(rd) = &mut self.reader {
            if !rd.anim.done(now) {
                active = true;
            } else if rd.closing {
                self.reader = None;
            }
        }
        if let Some(im) = &mut self.import {
            active = true;
            im.progress = approach(im.progress, im.target, dt, 240.0);
        }
        if let Some((_, at)) = &self.clipboard_hint {
            if at.elapsed() > Duration::from_millis(1600) {
                self.clipboard_hint = None;
            } else {
                active = true;
            }
        }
        if let Some((_, at)) = &self.import_hint {
            if at.elapsed() > Duration::from_millis(4500) {
                self.import_hint = None;
            } else {
                active = true;
            }
        }

        let can_show_skeleton =
            self.items.is_empty() && self.load_error.is_none() && self.lib.is_some();
        active |= self.loading.tick(now, can_show_skeleton);
        active |= self.card_exit.step(now);
        if let Some((due, clear, generation)) = self.deferred_query {
            if now >= due {
                self.deferred_query = None;
                if generation == self.view_gen {
                    self.request_query(clear);
                }
            }
            active = true;
        }

        // busy 只覆盖「Job 尚未跑完」；消息已到但还没被 pump_bg 消费的瞬间也要出帧，
        // 否则最后一帧 layout 发出的缩略图请求可能永远等不到下一次重绘。
        if self.bg.busy() || self.bg.has_pending_msgs() {
            active = true;
        }

        if self.perf_on {
            println!("FRAME_DT {:.3}", raw_dt * 1000.0);
            self.frame_dts
                .push_back(Duration::from_secs_f32(raw_dt.max(0.0)));
            if self.frame_dts.len() > 240 {
                self.frame_dts.pop_front();
            }
            self.frames_since_report += 1;
            if self.frames_since_report >= 120 {
                let mut ms: Vec<f32> = self
                    .frame_dts
                    .iter()
                    .map(|d| d.as_secs_f32() * 1000.0)
                    .collect();
                ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let avg = ms.iter().sum::<f32>() / ms.len() as f32;
                let p50 = ms[ms.len() / 2];
                let p95 = ms[(ms.len() * 95 / 100).min(ms.len() - 1)];
                let max = ms[ms.len() - 1];
                let over_8 = ms.iter().filter(|v| **v > 8.3).count();
                let over_16 = ms.iter().filter(|v| **v > 16.7).count();
                println!(
                    "FRAME n={} p50={p50:.2}ms p95={p95:.2}ms avg={avg:.2}ms max={max:.2}ms over8.3={over_8} over16.7={over_16}",
                    ms.len()
                );
                self.frame_dts.clear();
                self.frames_since_report = 0;
            }
        }

        if !self.pending_image_releases.is_empty() {
            let paths = std::mem::take(&mut self.pending_image_releases);
            let cache = self.image_cache.clone();
            cache.update(cx, |cache, cx| {
                for path in paths {
                    cache.release(&Resource::Path(path.into()), window, cx);
                }
            });
        }
        if !self.pending_backdrop_releases.is_empty() {
            let retired = std::mem::take(&mut self.pending_backdrop_releases);
            let count = retired.len();
            for image in retired {
                cx.drop_image(image, Some(window));
            }
            logging::line(
                "INFO",
                &format!("quicklook backdrop retired {count} image(s)"),
            );
        }

        // 必须在所有浮层/弹窗/菜单/气泡/通知/拖拽状态更新与清零之后再同步内嵌快照：
        // 否则关闭动画最后一帧清零（如 popup/dialog/overlay/reader）且停帧时，
        // WebView 永远收不到 set_visible(true) 而永久白屏。
        active |= self.sync_snapshot_webview(window, cx);
        active |= self.sync_video_webview(window, cx);
        self.snapshot_webview.maybe_reap_idle(now);
        self.snapshot_webview.flush_retired_images(window, cx);

        if active {
            window.request_animation_frame();
        }
    }

    // ---------- 键盘快捷键 ----------

    /// GPUI 与 WebView2 的 Space 松开共用：短按保留快看，长按松手关闭。
    fn finish_space_hold(&mut self, cx: &mut Context<Self>) {
        let action = crate::ui::detail_view::space_release_action(
            self.space_hold_opened_at.take(),
            Instant::now(),
        );
        if action == crate::ui::detail_view::SpaceRelease::Close
            && self
                .overlay
                .as_ref()
                .map(|ov| ov.mode == PreviewMode::QuickLook)
                .unwrap_or(false)
        {
            self.close_preview();
            cx.notify();
        }
    }

    fn handle_key_up(&mut self, ev: &KeyUpEvent, cx: &mut Context<Self>) {
        if ev.keystroke.key == "space" {
            self.finish_space_hold(cx);
        }
    }

    fn handle_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let cmd = mods.control || mods.platform;

        // 0. 快捷键速查浮层：模态吞掉其余按键；Esc 先清搜索词，再按一次关闭。
        if self.shortcuts_open {
            if key == "escape" {
                // 以输入框里的实际文本为准，避免观察尚未同步时误判为「空」而直接关窗。
                let typed = self.shortcut_search.read(cx).value().to_string();
                if typed.trim().is_empty() {
                    self.close_shortcuts(window, cx);
                } else {
                    self.shortcut_query.clear();
                    self.shortcut_search
                        .update(cx, |state, cx| state.set_value("", window, cx));
                    cx.notify();
                }
            }
            return;
        }

        // 0. 设置弹窗（含 ⌘, 切换关闭）
        if self.settings_tab.is_some() {
            if key == "escape" || (key == "," && cmd) {
                self.close_settings();
                cx.notify();
            }
            return;
        }
        // 0.1 Quiet 导出弹窗：必须先于全局 ⌘, —— 否则导出途中按 ⌘, 会误开设置页
        if self.quiet_dialog.is_some() {
            self.handle_quiet_dialog_key(key, cmd, window, cx);
            return;
        }

        if key == "," && cmd {
            self.open_settings(ui::settings_modal::SettingsTab::Extension, cx);
            return;
        }

        // 0.2 剪藏右栏内联输入态（底部添加标签 / 编辑批注）
        if let Some(clip) = &mut self.clip_reader {
            if clip.tag_input.is_some() || clip.editing_hl.is_some() {
                if key == "escape" {
                    clip.tag_input = None;
                    clip.editing_hl = None;
                    cx.notify();
                }
                return;
            }
        }

        // 0.3 欢迎页
        if self.welcome.is_some() {
            if key == "escape" {
                self.close_welcome();
                cx.notify();
            }
            return;
        }

        // 0.4 对话框（含确认弹窗与输入弹窗）
        if self.dialog.is_some() {
            if let Some(d) = &self.dialog {
                if d.closing || d.ime_key_consumed.replace(false) {
                    return;
                }
                if d.input
                    .as_ref()
                    .map(|input| input.read(cx).is_composing())
                    .unwrap_or(false)
                {
                    return;
                }
            }
            // 只接受无修饰键的单击 Enter/Esc；带修饰键交给输入组件或系统。
            let dialog_key = matches!(key, "escape" | "enter" | "return");
            if dialog_key
                && (ev.is_held
                    || mods.shift
                    || mods.control
                    || mods.platform
                    || mods.alt)
            {
                return;
            }
            match key {
                "escape" => {
                    self.cancel_dialog(cx);
                }
                "enter" | "return" => {
                    self.confirm_dialog(cx);
                }
                _ => {}
            }
            return;
        }

        // 0.5 搜索输入框聚焦态
        if self.search_focused {
            if key == "escape" {
                if self.search_text.trim().is_empty() {
                    self.dismiss_search_bar(window, cx);
                } else {
                    self.clear_search(window, cx);
                }
            }
            return;
        }

        // 0.6 检查器原地编辑态
        if self.editing.is_some() {
            if key == "escape" {
                self.editing = None;
                cx.notify();
            } else if cmd && matches!(key, "enter" | "return") {
                self.commit_edit(window, cx);
                cx.notify();
            }
            return;
        }

        // 0.7 弹出菜单 / 右键菜单打开时，未带修饰键的单键不穿透到底层列表；
        // Esc 只负责收起菜单，⌘/Ctrl 组合键仍照常生效。
        if (self.popup.is_some() || self.context_menu.is_some()) && (!cmd || key == "escape") {
            if key == "escape" {
                if self.context_menu.is_some() {
                    self.context_menu = None;
                } else {
                    self.close_popup();
                }
                cx.notify();
            }
            return;
        }

        // 0.8 标签/文件夹选择器：详情内打开时先由选择器收 Esc，不能被详情快捷键吞掉。
        if self.tag_picker_open || self.folder_picker_open {
            if key == "escape" {
                self.tag_picker_open = false;
                self.folder_picker_open = false;
                cx.notify();
            }
            return;
        }

        // 0.9 预览层级快捷键：QuickLook / Detail / StandaloneVideo 分流。
        if self.overlay.is_some() {
            let mode = self.overlay.as_ref().map(|ov| ov.mode);
            let video_open = self
                .overlay
                .as_ref()
                .and_then(|ov| ov.video.as_ref())
                .is_some();
            let standalone = self
                .overlay
                .as_ref()
                .and_then(|ov| ov.video.as_ref())
                .map(|v| v.standalone)
                .unwrap_or(false);
            // 空格统一走纯状态机：按住/长按连发吞掉；快看图片再按关闭，视频播放暂停。
            if key == "space" && matches!(mode, Some(PreviewMode::Detail | PreviewMode::QuickLook)) {
                let action = crate::ui::detail_view::space_press_action(
                    mode,
                    None,
                    None,
                    self.items.len(),
                    ev.is_held,
                    self.space_hold_opened_at.is_some(),
                    video_open,
                );
                match action {
                    crate::ui::detail_view::SpacePress::ToggleVideo => {
                        self.toggle_video_playback(cx)
                    }
                    crate::ui::detail_view::SpacePress::CloseQuickLook => self.close_preview(),
                    _ => {}
                }
                cx.notify();
                return;
            }
            if standalone_blocks_key(standalone, key, cmd) {
                // 只拦这些键，Esc/空格/F 等仍可正常用。
                if !matches!(key, "escape" | "space" | "f") {
                    cx.notify();
                    return;
                }
            }
            match mode {
                Some(PreviewMode::Detail) => {
                    match key {
                        "escape" => self.close_preview(),
                        "left" => self.preview_step(-1, cx),
                        "right" => self.preview_step(1, cx),
                        "f" if !cmd => {
                            if video_open {
                                self.toggle_video_muted(cx);
                            } else if let Some(id) = self
                                .overlay
                                .as_ref()
                                .and_then(|ov| self.items.get(ov.index))
                                .map(|i| i.id.clone())
                            {
                                self.toggle_favorite_for(vec![id], cx);
                            }
                        }
                        "c" if cmd => {
                            if let Some(id) = self
                                .overlay
                                .as_ref()
                                .and_then(|ov| self.items.get(ov.index))
                                .map(|i| i.id.clone())
                            {
                                self.bg.send(Job::CopyItems(vec![id]));
                            }
                        }
                        "delete" | "backspace" => self.delete_current_preview_item(cx),
                        "0" if cmd => self.toggle_preview_actual(),
                        "i" if cmd => self.toggle_inspector(),
                        "?" if !cmd => {
                            // 速查卡是模态：先拆原生视频，避免 WebView 盖住卡片。
                            self.video_webview.destroy();
                            self.open_shortcuts(window, cx);
                        }
                        _ => {}
                    }
                    cx.notify();
                    return;
                }
                Some(PreviewMode::QuickLook) => {
                    match key {
                        "escape" => self.close_preview(),
                        "left" => self.preview_step(-1, cx),
                        "right" => self.preview_step(1, cx),
                        "enter" | "return" => {
                            if let Some(ix) = self.overlay.as_ref().map(|ov| ov.index) {
                                self.open_detail(ix, cx);
                            }
                        }
                        "0" if cmd => self.toggle_preview_actual(),
                        "0" => {
                            if let Some(ov) = &mut self.overlay {
                                ov.zoom = 1.0;
                                ov.actual = false;
                                ov.pan = point(px(0.), px(0.));
                            }
                        }
                        "1" => {
                            if let Some(ov) = &mut self.overlay {
                                ov.actual = true;
                                ov.zoom = 1.0;
                                ov.pan = point(px(0.), px(0.));
                            }
                        }
                        "f" if !cmd => {
                            if video_open {
                                self.toggle_video_muted(cx);
                            } else if let Some(id) = self
                                .overlay
                                .as_ref()
                                .and_then(|ov| self.items.get(ov.index))
                                .map(|i| i.id.clone())
                            {
                                self.toggle_favorite_for(vec![id], cx);
                            }
                        }
                        "c" if cmd => {
                            if let Some(id) = self
                                .overlay
                                .as_ref()
                                .and_then(|ov| self.items.get(ov.index))
                                .map(|i| i.id.clone())
                            {
                                self.bg.send(Job::CopyItems(vec![id]));
                            }
                        }
                        "delete" | "backspace" => self.delete_current_preview_item(cx),
                        "i" if cmd => self.toggle_inspector(),
                        "?" if !cmd => {
                            self.video_webview.destroy();
                            self.open_shortcuts(window, cx);
                        }
                        _ => {}
                    }
                    cx.notify();
                    return;
                }
                _ => {
                    // StandaloneVideo：保持既有全屏视频快捷键零回归。
                    match key {
                        "escape" => self.close_preview(),
                        "," if cmd => {
                            self.open_settings(ui::settings_modal::SettingsTab::Extension, cx);
                        }
                        "?" => {
                            self.video_webview.destroy();
                            self.shortcuts_open = true;
                            self.shortcut_query.clear();
                            self.popup = None;
                            self.context_menu = None;
                            self.tag_picker_open = false;
                            self.folder_picker_open = false;
                        }
                        "space" if video_open => self.toggle_video_playback(cx),
                        "left" => self.preview_step(-1, cx),
                        "right" => self.preview_step(1, cx),
                        "f" if !cmd => self.toggle_video_muted(cx),
                        "c" if cmd => {}
                        "delete" | "backspace" => self.delete_current_preview_item(cx),
                        _ => {}
                    }
                    cx.notify();
                    return;
                }
            }
        }

        // 0.4 阅读页叠层快捷键
        if self.reader.is_some() {
            match key {
                "escape" => self.close_reader(),
                "c" if cmd => self.reader_copy(cx),
                _ => {}
            }
            cx.notify();
            return;
        }

        // 5.4 剪藏阅读区：Shift+E 打开分享 / 导出菜单（E 已统一给「归档 / 取消归档」）。
        if mods.shift && !cmd && !mods.alt && key == "e" && self.space == AppSpace::Clips {
            if self.clip_reader.is_some() {
                if self.popup == Some(PopupKind::ReaderShare) {
                    self.close_popup();
                } else {
                    self.open_popup(PopupKind::ReaderShare, false);
                }
                cx.notify();
                return;
            }
        }

        // 5.5 剪藏阅读区：划词标注撤销/重做 + 顶栏动作快捷键。
        // 搜索框、批注输入框、检查器编辑态已在上方提前 return，绝不抢文本输入框的撤销。
        if cmd && self.space == AppSpace::Clips && self.clip_reader.is_some() {
            if key == "o" || key == "O" {
                self.open_current_clip_source_url();
                cx.notify();
                return;
            }
            if key == "z" {
                if mods.shift {
                    self.redo_highlight_change(cx);
                } else {
                    self.undo_highlight_change(cx);
                }
                cx.notify();
                return;
            }
            if key == "y" {
                self.redo_highlight_change(cx);
                cx.notify();
                return;
            }
            if mods.shift {
                match key {
                    "f" => {
                        self.toggle_clip_focus(cx);
                        return;
                    }
                    "h" => {
                        if let Some(c) = &mut self.clip_reader {
                            c.annotations_open = !c.annotations_open;
                        }
                        self.close_popup();
                        cx.notify();
                        return;
                    }
                    "e" => {
                        if self.popup == Some(PopupKind::ReaderShare) {
                            self.close_popup();
                        } else {
                            self.open_popup(PopupKind::ReaderShare, false);
                        }
                        cx.notify();
                        return;
                    }
                    "a" => {
                        self.toggle_clip_archive(cx);
                        return;
                    }
                    _ => {}
                }
            }
        }

        // 5.7 图库空格：优先已选，其次当前悬停卡片；短按/长按由 key_up 收尾。
        if self.space == AppSpace::Gallery
            && key == "space"
            && self.overlay.is_none()
            && !ev.is_held
            && !cmd
            && !mods.shift
            && !mods.alt
        {
            let selected = self
                .selection
                .first()
                .and_then(|id| self.items.iter().position(|item| &item.id == id));
            if let crate::ui::detail_view::SpacePress::Open(ix) =
                crate::ui::detail_view::space_press_action(
                    None,
                    selected,
                    self.hovered_gallery_item,
                    self.items.len(),
                    ev.is_held,
                    self.space_hold_opened_at.is_some(),
                    false,
                )
            {
                self.open_quicklook_from_gallery(ix, window, cx);
                cx.notify();
            }
            return;
        }

        // 6. 画廊主视图快捷键
        match key {
            "escape" => {
                if self
                    .clip_reader
                    .as_ref()
                    .and_then(|c| c.pending_sel.as_ref())
                    .is_some()
                {
                    if let Some(c) = &mut self.clip_reader {
                        c.pending_sel = None;
                        if let Some(tv) = c.tv_state.clone() {
                            tv.update(cx, |s, cx| s.clear_selection(cx));
                        }
                    }
                } else if self.context_menu.is_some() {
                    self.context_menu = None;
                } else if self.search_open {
                    self.dismiss_search_bar(window, cx);
                } else if self.popup.is_some() {
                    self.close_popup();
                } else if self.tag_picker_open || self.folder_picker_open {
                    self.tag_picker_open = false;
                    self.folder_picker_open = false;
                } else if self.space == AppSpace::Clips && !self.inspector_state.collapsed() {
                    // 剪藏检查器是按需悬浮的：Esc 先收起它，再按一次才清文章选中。
                    self.set_inspector_open(false);
                } else if !self.selection.is_empty() {
                    self.selection.clear();
                    self.load_selection();
                } else if !self.search_text.trim().is_empty() {
                    self.clear_search(window, cx);
                }
            }
            "space" if self.space == AppSpace::Clips => {
                if let Some(ix) = self
                    .selection
                    .first()
                    .and_then(|id| self.items.iter().position(|i| &i.id == id))
                {
                    self.open_any(ix, window, cx);
                } else if !self.items.is_empty() {
                    self.select_index(0, false, cx);
                    self.open_any(0, window, cx);
                }
            }
            "enter" | "return" => {
                if self.space == AppSpace::Gallery {
                    if let Some(ix) = self.gallery_target_index() {
                        self.open_detail(ix, cx);
                    } else if !self.items.is_empty() {
                        self.open_detail(0, cx);
                    }
                } else if let Some(ix) = self
                    .selection
                    .first()
                    .and_then(|id| self.items.iter().position(|i| &i.id == id))
                {
                    self.open_any(ix, window, cx);
                } else if !self.items.is_empty() {
                    self.select_index(0, false, cx);
                    self.open_any(0, window, cx);
                }
            }
            "left" | "right" | "up" | "down" => {
                self.navigate_arrow(key, mods.shift, cx);
            }
            "a" if cmd => {
                self.selection = self.items.iter().map(|i| i.id.clone()).collect();
                self.anchor_ix = if self.items.is_empty() { None } else { Some(0) };
                self.load_selection();
            }
            "=" | "+" if cmd && self.space == AppSpace::Clips => {
                let next = (self.settings.reader_font_size + 1).min(22);
                self.settings.reader_font_size = next;
                self.save_preferences();
                self.show_notice(format!("正文字号 {next} px"));
            }
            "-" if cmd && self.space == AppSpace::Clips => {
                let next = self.settings.reader_font_size.saturating_sub(1).max(13);
                self.settings.reader_font_size = next;
                self.save_preferences();
                self.show_notice(format!("正文字号 {next} px"));
            }
            "0" if cmd && self.space == AppSpace::Clips => {
                self.settings.reader_font_size = 15;
                self.save_preferences();
                self.show_notice("正文字号已重置为 15 px".into());
            }
            "c" if cmd => {
                if self.space == AppSpace::Clips && self.clip_reader.is_some() {
                    self.clip_reader_copy(cx);
                } else if !self.selection.is_empty() {
                    self.bg.send(Job::CopyItems(self.selection.clone()));
                }
            }
            "1" if cmd => self.set_space(AppSpace::Clips, window, cx),
            "2" if cmd => self.set_space(AppSpace::Gallery, window, cx),
            "o" | "O" if !cmd && !mods.alt => {
                self.open_current_clip_source_url();
            }
            "v" if cmd => {
                let target_folder = self.current_folder_id();
                self.import_from_clipboard(target_folder, cx);
            }
            "f" if cmd => {
                if self.search_open {
                    self.dismiss_search_bar(window, cx);
                } else {
                    self.search_open = true;
                    let fh = self.search.read(cx).focus_handle(cx);
                    fh.focus(window, cx);
                }
            }
            "f" if !cmd => {
                // 剪藏下阅读区可能开着文章而选区为空：先与阅读栏对齐再切星标。
                self.sync_clip_selection_with_reader();
                if !self.selection.is_empty() {
                    let ids = self.selection.clone();
                    self.toggle_favorite_for(ids, cx);
                }
            }
            "e" if !cmd && !mods.alt && !mods.shift => {
                self.archive_toggle_selection(cx);
            }
            "t" if !cmd && !mods.alt && !mods.shift => {
                self.open_picker_for_selection(true, cx);
            }
            "m" if !cmd && !mods.alt && !mods.shift => {
                self.open_picker_for_selection(false, cx);
            }
            "j" if !cmd && !mods.alt && !mods.shift => {
                self.navigate_arrow("down", false, cx);
            }
            "k" if !cmd && !mods.alt && !mods.shift => {
                self.navigate_arrow("up", false, cx);
            }
            // 只认 Shift+/ 产出的 "?"：裸 "/" 不弹速查卡（避免与搜索习惯冲突）。
            "?" if !cmd && !mods.alt => {
                self.open_shortcuts(window, cx);
            }
            "u" | "U" => {
                if !cmd && self.nav == NavSel::Archived && !self.selection.is_empty() {
                    let ids = self.selection.clone();
                    let n = ids.len();
                    self.set_status_for(ids, ItemStatus::Filed, format!("已取消归档 {n} 项"), cx);
                }
            }
            "\\" if cmd => {
                let next = !self.sidebar_collapsed;
                self.set_sidebar_collapsed(next);
            }
            "i" if cmd => {
                self.toggle_inspector();
            }
            "[" if cmd => self.hist_back(window, cx),
            "]" if cmd => self.hist_forward(window, cx),
            "=" | "+" if cmd => self.adjust_tile_scale(28.0),
            "-" if cmd => self.adjust_tile_scale(-28.0),
            "0" if cmd => self.adjust_tile_scale(0.0),
            "delete" | "backspace" => {
                if !self.selection.is_empty() {
                    let ids = self.selection.clone();
                    if self.nav == NavSel::Trash {
                        self.open_confirm_purge_dialog(ids, cx);
                    } else {
                        self.trash_items(ids, cx);
                    }
                }
            }
            "pagedown" | "pageup" | "home" | "end" => {
                let viewport = self.list_handle.bounds().size.height.as_f32();
                let content = self.list_handle.content_size().height.as_f32();
                let current = -self.list_handle.offset().y.as_f32();
                let target = match key {
                    "pagedown" => current + viewport * 0.9,
                    "pageup" => current - viewport * 0.9,
                    "home" => 0.0,
                    _ => (content - viewport).max(0.0),
                }
                .clamp(0.0, (content - viewport).max(0.0));
                self.list_handle.set_offset(point(px(0.), px(-target)));
            }
            _ => {}
        }
        cx.notify();
    }
}

impl AppView {
    /// Windows 一体化自绘窗口控制：最小化 / 最大化（还原）/ 关闭。
    ///
    /// 命中区使用原生 `WindowControlArea`，保留 Windows 靠边分屏、双击最大化与关闭拦截；
    /// macOS 走系统红绿灯，完全不进入此函数。
    #[cfg(not(target_os = "macos"))]
    fn render_window_controls(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.palette;
        let maximized = window.is_maximized();
        let close_hover = self.hover_value("win:close");
        let min_hover = self.hover_value("win:min");
        let max_hover = self.hover_value("win:max");

        let mut bar = h_flex()
            .absolute()
            .top_0()
            .right_0()
            .h(px(52.))
            .pr(px(8.))
            .pl(px(4.))
            .gap(px(2.))
            .items_center();

        // 与右侧工具内容之间留一条极细分组线，避免按钮像飘在工具栏里。
        bar = bar.child(div().w(px(1.)).h(px(16.)).mr(px(4.)).bg(p.divider));

        #[allow(unused_mut)]
        let mut min_btn = div()
            .id("win:min")
            .w(px(36.))
            .h(px(28.))
            .rounded(px(7.))
            .bg(alpha_mul(p.hover, min_hover))
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .cursor_pointer()
            .child(icon_el(IconName::Minus, 14., p.text_secondary))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("win:min", if *h { 1. } else { 0. });
                cx.notify();
            }));
        #[allow(unused_mut)]
        let mut max_btn = div()
            .id("win:max")
            .w(px(36.))
            .h(px(28.))
            .rounded(px(7.))
            .bg(alpha_mul(p.hover, max_hover))
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .cursor_pointer()
            .child(icon_el(
                if maximized {
                    IconName::Minimize2
                } else {
                    IconName::Maximize2
                },
                13.,
                p.text_secondary,
            ))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("win:max", if *h { 1. } else { 0. });
                cx.notify();
            }));
        #[allow(unused_mut)]
        let mut close_btn = div()
            .id("win:close")
            .w(px(36.))
            .h(px(28.))
            .rounded(px(7.))
            .bg(alpha_mul(p.danger, close_hover * 0.9))
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .cursor_pointer()
            .child(icon_el(
                IconName::X,
                14.,
                if close_hover > 0.5 {
                    white()
                } else {
                    p.text_secondary
                },
            ))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("win:close", if *h { 1. } else { 0. });
                cx.notify();
            }));

        #[cfg(target_os = "windows")]
        {
            min_btn = min_btn.window_control_area(WindowControlArea::Min);
            max_btn = max_btn.window_control_area(WindowControlArea::Max);
            close_btn = close_btn.window_control_area(WindowControlArea::Close);
        }
        #[cfg(target_os = "linux")]
        {
            min_btn = min_btn.on_click(|_, window, _| window.minimize_window());
            max_btn = max_btn.on_click(|_, window, _| window.zoom_window());
            close_btn = close_btn.on_click(|_, window, _| window.remove_window());
        }

        Some(bar.child(min_btn).child(max_btn).child(close_btn))
    }

    #[cfg(target_os = "macos")]
    fn render_window_controls(&self, _window: &Window, _cx: &mut Context<Self>) -> Option<Div> {
        None
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        boot_perf::first_frame();
        let vp = window.viewport_size();
        self.viewport_w = vp.width.as_f32();
        self.viewport_h = vp.height.as_f32();
        if !self.focused_once {
            self.grid_focus.focus(window, cx);
            self.focused_once = true;
        }
        self.tick_animations(window, cx);
        self.sync_layout();

        let is_clips = self.space == AppSpace::Clips;
        let sidebar = if is_clips && self.clip_focus_mode {
            div().w(px(0.)).h_full().overflow_hidden()
        } else {
            self.render_sidebar(window, cx)
        };
        let content = self.render_content(window, cx);
        let reader_pane = if is_clips {
            Some(self.render_reader_pane(window, cx))
        } else {
            None
        };
        let inspector = self.render_inspector(window, cx);
        let notice_layers = self.render_notice_layers(cx);
        let update_pill = self.render_update_pill(cx);
        let sel_popover = self.render_selection_popover(cx);
        let root_popup = self.render_root_popup(window, cx);
        let ctx_menu = self.render_context_menu(window, cx);
        let overlay = self.render_overlay(window, cx);
        let reader = self.render_reader(window, cx);
        let settings_dlg = self.render_settings_modal(window, cx);
        let shortcuts = self.render_shortcuts_overlay(cx);
        let quiet_dlg = self.render_quiet_export_dialog(window, cx);
        let dialog = self.render_dialog(window, cx);
        let welcome = self.render_welcome(window, cx);
        let window_controls = self.render_window_controls(window, cx);
        let drag = self.render_drag_overlay(self.drag_count);

        let show_sidebar_splitter = !(is_clips && self.clip_focus_mode) && !self.sidebar_collapsed;
        let show_feed_splitter = is_clips && !self.clip_focus_mode;
        let drag_active = self.pane_drag.map(|d| d.kind);

        let make_splitter = |id: &'static str, kind: PaneDragKind, cx: &mut Context<Self>| {
            let p = self.palette;
            let active = drag_active == Some(kind);
            let hover = self.hover_value(id);
            let line_alpha = if active { 0.9 } else { hover * 0.65 };
            let line_bg = if line_alpha > 0.01 {
                crate::palette::alpha_mul(p.accent, line_alpha)
            } else {
                crate::palette::transparent()
            };
            div()
                .id(id)
                .w(px(6.))
                .ml(px(-3.))
                .mr(px(-3.))
                .h_full()
                .flex_shrink_0()
                .cursor(CursorStyle::ResizeLeftRight)
                .flex()
                .justify_center()
                .child(div().w(px(2.)).h_full().bg(line_bg))
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(id, if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let start_w = match kind {
                            PaneDragKind::Sidebar => this.sidebar_w,
                            PaneDragKind::ClipFeed => this.clip_feed_w,
                        };
                        this.pane_drag = Some(PaneDrag {
                            kind,
                            start_x: ev.position.x.as_f32(),
                            start_w,
                        });
                        cx.notify();
                    }),
                )
        };

        let sb_splitter = if show_sidebar_splitter {
            Some(make_splitter("split:sidebar", PaneDragKind::Sidebar, cx))
        } else {
            None
        };
        let feed_splitter = if show_feed_splitter {
            Some(make_splitter("split:feed", PaneDragKind::ClipFeed, cx))
        } else {
            None
        };

        let focus = self.grid_focus.clone();
        let is_fullscreen = window.is_fullscreen();
        let glass_sidebar_w = if (is_clips && self.clip_focus_mode) || self.sidebar_collapsed {
            0.0
        } else {
            self.sidebar_spring.value.clamp(0.0, 400.0)
        };
        let glass_w = if crate::palette::glass_enabled() {
            glass_sidebar_w
        } else {
            0.0
        };
        self.native_glass
            .sync(glass_w, self.palette.is_dark, is_fullscreen, window);
        self.sync_quicklook_glass(window);
        let mut root = h_flex()
            .size_full()
            .bg(crate::palette::glass_window(&self.palette, is_fullscreen))
            .text_color(self.palette.text)
            .text_size(px(13.))
            .track_focus(&focus)
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let Some(drag) = this.pane_drag else {
                    return;
                };
                let dx = ev.position.x.as_f32() - drag.start_x;
                match drag.kind {
                    PaneDragKind::Sidebar => {
                        let max_sb = (this.viewport_w - 520.0)
                            .clamp(SIDEBAR_MIN_W, SIDEBAR_MAX_W);
                        let next = (drag.start_w + dx).clamp(SIDEBAR_MIN_W, max_sb);
                        this.sidebar_w = next;
                        this.sidebar_spring.snap(next);
                    }
                    PaneDragKind::ClipFeed => {
                        let max_feed = (this.viewport_w - this.sidebar_spring.value - 380.0)
                            .clamp(CLIP_FEED_MIN_W, CLIP_FEED_MAX_W);
                        let next = (drag.start_w + dx).clamp(CLIP_FEED_MIN_W, max_feed);
                        this.clip_feed_w = next;
                    }
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                    if this.pane_drag.take().is_some() {
                        this.save_preferences();
                        cx.notify();
                    } else if let Some(c) = &mut this.clip_reader {
                        if c.was_selecting {
                            let anchor = c.sel_anchor_pos.unwrap_or(ev.position);
                            let mid_x = (anchor.x.as_f32() + ev.position.x.as_f32()) * 0.5;
                            let top_y = anchor.y.as_f32().min(ev.position.y.as_f32());
                            c.sel_popover_pos = Some(point(px(mid_x), px(top_y)));
                            c.sync_sel_frames = c.sync_sel_frames.max(2);
                            cx.notify();
                        }
                    }
                }),
            )
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.handle_key(ev, window, cx);
            }))
            .on_key_up(cx.listener(|this, ev: &KeyUpEvent, _, cx| {
                this.handle_key_up(ev, cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                let p = paths.paths().to_vec();
                this.drag_count = 0;
                if !p.is_empty() && this.lib.is_some() {
                    // 在某文件夹视图下拖入文件，默认直接归入该文件夹！
                    let target = this.current_folder_id();
                    this.start_import_into(vec![ImportSource::Paths(p)], target);
                }
                cx.notify();
            }))
            .on_drag_move::<ExternalPaths>(cx.listener(
                |this, ev: &DragMoveEvent<ExternalPaths>, _window, cx| {
                    this.drag_count = ev.drag(cx).paths().len();
                    cx.notify();
                },
            ))
            .child(sidebar)
            .children(sb_splitter)
            .child(content);

        if let Some(rp) = reader_pane {
            root = root.children(feed_splitter).child(rp);
        } else {
            root = root.child(inspector);
            return div()
                .size_full()
                .relative()
                .child(root)
                .children(update_pill)
                .children(root_popup)
                .children(drag)
                .children(ctx_menu)
                .children(dialog)
                .children(overlay)
                .children(reader)
                .children(settings_dlg)
                .children(shortcuts)
                .children(quiet_dlg)
                .children(welcome)
                .children(notice_layers)
                .children(window_controls);
        }

        div()
            .size_full()
            .relative()
            .child(root)
            .child(inspector)
            .children(update_pill)
            .children(sel_popover)
            .children(root_popup)
            .children(drag)
            .children(ctx_menu)
            .children(dialog)
            .children(overlay)
            .children(reader)
            .children(settings_dlg)
            .children(shortcuts)
            .children(quiet_dlg)
            .children(welcome)
            .children(notice_layers)
            .children(window_controls)
    }
}

fn resolve_palette(pref: ThemePref, cx: &mut App) -> Palette {
    let dark = match pref {
        ThemePref::Light => false,
        ThemePref::Dark => true,
        ThemePref::System => Theme::global(cx).is_dark(),
    };
    if dark {
        Palette::dark()
    } else {
        Palette::light()
    }
}

/// URL → 站点名（host 去 www.）；解析不出时返回 None。
pub(crate) fn site_name(url: Option<&str>) -> Option<String> {
    let url = url?.trim();
    if url.is_empty() {
        return None;
    }
    let rest = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(url);
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    if host.is_empty() {
        return None;
    }
    // 全软件统一来源标：列表卡、瀑布流、图片详情与阅读区共用这一份白名单。
    // 只认正文主域，developer.x.com / help.x.com / live.bilibili.com 等保持原主机名。
    let brand = match host {
        "x.com" | "mobile.x.com" | "pro.x.com" | "twitter.com" | "mobile.twitter.com" => "X",
        "unsplash.com" | "images.unsplash.com" | "plus.unsplash.com" => "Unsplash",
        "xiaohongshu.com" | "xhslink.com" => "小红书",
        // 只认公众号内容域；open./developers.weixin.qq.com 保持原主机名。
        "mp.weixin.qq.com" => "微信公众号",
        "bilibili.com" | "m.bilibili.com" | "t.bilibili.com" | "space.bilibili.com"
        | "b23.tv" => "哔哩哔哩",
        _ => return Some(host.to_string()),
    };
    Some(brand.to_string())
}

/// 把正文 Markdown 中的本地图片目的地（`files/...`）改成绝对 `file:///` 路径。
fn absolutize_markdown_images(markdown: &str, dir: &std::path::Path) -> String {
    let base = clipboard::file_url(dir);
    let base = base.trim_end_matches('/');
    markdown
        .replace("](<files/", &format!("](<{base}/files/"))
        .replace("](files/", &format!("]({base}/files/"))
        .replace("src=\"files/", &format!("src=\"{base}/files/"))
        .replace("src='files/", &format!("src='{base}/files/"))
}

fn platform_font_family() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        ".AppleSystemUIFont"
    }
    #[cfg(target_os = "windows")]
    {
        "Segoe UI Variable"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "sans-serif"
    }
}

fn apply_theme(pref: ThemePref, cx: &mut App) {
    match pref {
        ThemePref::Light => Theme::change(ThemeMode::Light, None, cx),
        ThemePref::Dark => Theme::change(ThemeMode::Dark, None, cx),
        ThemePref::System => Theme::sync_system_appearance(None, cx),
    }
    let p = resolve_palette(pref, cx);
    Theme::update(cx, |t| {
        t.font_family = platform_font_family().into();
        t.font_size = px(13.);
        // macOS 原生液态玻璃模式下，gpui-component 的 RootPlugin 会用 `t.colors.background` 铺满整窗；
        // 这里设为透明才能让底层的原生 `NSGlassEffectView` 真正透出来（右侧内容/阅读区各自显式绘制实色底）。
        t.colors.background = if crate::palette::glass_enabled() {
            crate::palette::transparent()
        } else {
            p.canvas
        };
        t.colors.foreground = p.text;
        t.colors.border = p.border;
        t.colors.muted_foreground = p.text_secondary;
        t.colors.input = p.border;
        t.colors.accent = p.hover;
        t.colors.accent_foreground = p.text;
        t.colors.primary = p.accent;
        t.colors.primary_foreground = rgb(0xFFFFFF).into();
        t.colors.selection = crate::palette::alpha_mul(p.accent, 0.24);
        t.colors.sidebar = p.sidebar;
        t.colors.sidebar_foreground = p.text;
        t.colors.sidebar_border = p.divider;
    });
}

/// 当前窗口可持久化的窗口态：只在「可见 + 窗口态」时取。
///
/// Windows 最小化会把 `bounds()` 报成 `-32000`（`WM_MOVE`），但 `is_maximized()`
/// 仍为 false；`window_bounds()` 在 Windows 走 `GetWindowPlacement.rcNormalPosition`，
/// 拿到的始终是还原后的真实位置，不会被最小化污染。
/// 选中项是否「全部已归档」：状态未知（不在已知列表里）时回退到当前视图。
fn selection_all_archived(
    ids: &[ItemId],
    known: &[(ItemId, ItemStatus)],
    fallback_archived: bool,
) -> bool {
    ids.iter().all(|id| {
        known
            .iter()
            .find(|(known_id, _)| known_id == id)
            .map(|(_, status)| *status == ItemStatus::Archived)
            .unwrap_or(fallback_archived)
    })
}

fn saved_window_bounds(window: &Window) -> Option<window_state::SavedBounds> {
    if !window.is_visible() || window.is_maximized() || window.is_fullscreen() {
        return None;
    }
    let WindowBounds::Windowed(bounds) = window.window_bounds() else {
        return None;
    };
    let saved = window_state::SavedBounds::new(
        bounds.origin.x.as_f32(),
        bounds.origin.y.as_f32(),
        bounds.size.width.as_f32(),
        bounds.size.height.as_f32(),
    );
    saved.is_valid().then_some(saved)
}

fn main() {
    // 最早阶段落盘日志：Windows GUI 子系统没有控制台，闪退只能靠这里留痕。
    logging::install();
    boot_perf::start();
    // 开发版 / 正式版身份：影响名称、系统标识、端口段、自动更新，以及配置/日志目录
    // （正式版 `fullfold` 不变，开发版 `fullfold-dev` 完全隔离）。
    let edition = edition::current();
    // 窗口创建前应用持久化的「透明玻璃效果」，决定初始 WindowBackgroundAppearance。
    let boot_settings = settings::load();
    palette::set_translucent_glass(boot_settings.translucent_glass);
    let app = gpui_kit::application().with_assets(gpui_kit::assets::AllAssets);

    app.run(move |cx| {
        gpui_kit::init(cx);
        // 进程级身份：只有开发版设置显式 AppUserModelID（Windows 任务栏/通知）；
        // 正式版保持系统按 exe 路径推导的隐式身份，与安装器快捷方式一致，避免固定任务栏后出现双图标。
        // macOS 的 Bundle ID 来自 Info.plist，这一步本来就是无操作。
        if edition.sets_explicit_aumid() {
            cx.set_app_identity(edition.bundle_id(), edition.app_name());
        }
        // KaTeX 字体只注册一次；正文公式排版依赖它。
        math::load_fonts(cx);
        apply_theme(ThemePref::Light, cx);

        #[cfg(target_os = "macos")]
        let (titlebar, window_background, use_display_p3) = (
            Some(TitlebarOptions {
                // 透明标题栏不绘制文字，但原生窗口标题仍会出现在「窗口」菜单、
                // 调度中心与辅助功能里：开发版必须带 [DEV]。
                title: Some(edition.window_title().into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(16.), px(20.))),
            }),
            // 支持 macOS 26+ 原生 NSGlassEffectView 时使用 Transparent，避免旧 NSVisualEffectView 叠白冲淡液态玻璃；
            // 用户关闭「透明玻璃效果」时整个窗口退回不透明底色。
            if !boot_settings.translucent_glass {
                WindowBackgroundAppearance::Opaque
            } else if crate::native_glass::supported() {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Blurred
            },
            true,
        );

        #[cfg(not(target_os = "macos"))]
        let (titlebar, window_background, use_display_p3) = (
            Some(TitlebarOptions {
                title: Some(edition.window_title().into()),
                // Windows 自绘一体化顶栏：隐藏系统白色标题栏，保留 DWM 阴影与靠边分屏命中。
                appears_transparent: cfg!(target_os = "windows"),
                traffic_light_position: None,
            }),
            if crate::palette::glass_enabled() {
                WindowBackgroundAppearance::Blurred
            } else {
                WindowBackgroundAppearance::Opaque
            },
            false,
        );

        let win_size = if std::env::var("FULLFOLD_SHOWCASE_SCENE").is_ok() {
            size(px(1220.), px(762.))
        } else {
            size(px(1360.), px(860.))
        };
        // 窗口位置与尺寸：有保存值就按当前屏幕钳制恢复，否则居中。
        const MIN_WIN_W: f32 = 1040.0;
        const MIN_WIN_H: f32 = 660.0;
        let showcase = std::env::var("FULLFOLD_SHOWCASE_SCENE").is_ok();
        // 显示器可用区（已扣任务栏 / 菜单栏）与对应 DisplayId：恢复副屏坐标时
        // 必须把命中的那块屏一并交给 WindowOptions，否则 GPUI 会用主屏校验并丢弃保存值。
        let screens: Vec<(DisplayId, window_state::ScreenRect)> = if showcase {
            Vec::new()
        } else {
            cx.displays()
                .iter()
                .map(|d| {
                    let b = d.visible_bounds();
                    (
                        d.id(),
                        window_state::ScreenRect::new(
                            b.origin.x.as_f32(),
                            b.origin.y.as_f32(),
                            b.size.width.as_f32(),
                            b.size.height.as_f32(),
                        ),
                    )
                })
                .collect()
        };
        let rects: Vec<window_state::ScreenRect> = screens.iter().map(|(_, r)| *r).collect();
        let saved = if showcase {
            None
        } else {
            boot_settings.window_bounds().filter(|b| b.is_valid())
        };
        let (restored, screen_ix) = match saved {
            Some(saved) => window_state::clamp_bounds_on_screen(saved, &rects, MIN_WIN_W, MIN_WIN_H),
            None => (
                window_state::centered_bounds(
                    &rects,
                    win_size.width.as_f32(),
                    win_size.height.as_f32(),
                    MIN_WIN_W,
                    MIN_WIN_H,
                ),
                if rects.is_empty() { None } else { Some(0) },
            ),
        };
        let window_bounds = if screens.is_empty() {
            WindowBounds::centered(None, win_size, cx)
        } else {
            WindowBounds::Windowed(Bounds {
                origin: point(px(restored.x), px(restored.y)),
                size: size(px(restored.w), px(restored.h)),
            })
        };
        let window_options = WindowOptions {
            window_bounds: Some(window_bounds),
            display_id: screen_ix.and_then(|ix| screens.get(ix).map(|(id, _)| *id)),
            window_min_size: Some(size(px(MIN_WIN_W), px(MIN_WIN_H))),
            titlebar,
            window_background,
            use_display_p3,
            ..Default::default()
        };

        gpui_kit::open_window(window_options, cx, |window, cx| {
            boot_perf::mark("window");
            cx.new(|cx| AppView::new(window, cx))
        })
        .expect("无法打开窗口");
    });
}

#[cfg(test)]
mod selection_tests {
    // 不能 `use super::*`：会把 `gpui_kit::*` 里的测试宏带进来遮住 `#[test]`。
    use super::{
        normalize_player_key, original_needs_request, preview_index_after_refresh,
        preview_target_after_removal, selection_all_archived, standalone_blocks_key, ItemId,
        ItemStatus,
    };

    fn ids(list: &[&str]) -> Vec<ItemId> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn standalone_video_blocks_list_operations() {
        // 文章内嵌视频：翻页/删除/复制都会误伤图库首条，必须全拦。
        for key in ["left", "right", "delete", "backspace"] {
            assert!(standalone_blocks_key(true, key, false), "{key}");
        }
        assert!(standalone_blocks_key(true, "c", true));
        // 普通视频与图片不受影响。
        assert!(!standalone_blocks_key(false, "delete", false));
        assert!(!standalone_blocks_key(false, "left", false));
        // 其它键（Esc/空格/F）仍可用。
        assert!(!standalone_blocks_key(true, "escape", false));
        assert!(!standalone_blocks_key(true, "space", false));
        assert!(!standalone_blocks_key(true, "f", false));
        // 不带修饰的 c 不是复制。
        assert!(!standalone_blocks_key(true, "c", false));
        // WebView 转发的是 KeyboardEvent.code，归一化后同样被拦。
        for code in ["ArrowLeft", "ArrowRight", "Delete", "Backspace"] {
            let key = normalize_player_key(code);
            assert!(standalone_blocks_key(true, &key, false), "{code}");
        }
        // 归一化不改变正常按键语义。
        assert_eq!(normalize_player_key("Space"), "space");
        assert_eq!(normalize_player_key("Escape"), "escape");
        assert_eq!(normalize_player_key("Settings"), "settings");
    }

    #[test]
    fn preview_advances_by_one_after_removal() {
        // [V0, V1, V2, V3] 删 V1：后面的项整体前移，预览停在原位置（新的 V2）。
        let all_video = [true, true, true, true];
        assert_eq!(preview_target_after_removal(1, &all_video), Some(1));
        assert_eq!(preview_target_after_removal(0, &all_video), Some(0));
        // 删最后一条：回退到上一条，不能越界。
        assert_eq!(preview_target_after_removal(3, &all_video), Some(2));
        // 中间夹着文章：顺延到下一条可预览项（下标已按删除后折算）。
        let mixed = [true, false, true, false];
        // 删第 0 条后，第 2 条前移到 1。
        assert_eq!(preview_target_after_removal(0, &mixed), Some(1));
        // 当前之后没有可预览项：回退。
        assert_eq!(preview_target_after_removal(2, &mixed), Some(0));
        // 只有自己可预览：删完就关预览。
        assert_eq!(preview_target_after_removal(0, &[true, false]), None);
        // 越界不 panic。
        assert_eq!(preview_target_after_removal(9, &all_video), None);
        assert_eq!(preview_target_after_removal(0, &[]), None);
    }


    #[test]
    fn preview_refresh_finds_by_id_then_advances() {
        // 原项仍在：按稳定 ID 找回新下标，即使列表顺序变了。
        assert_eq!(
            preview_index_after_refresh(
                1,
                Some("b"),
                &[true, true],
                &ids(&["b", "c"]),
                &[true, true],
            ),
            Some(0)
        );
        // 原项被移除：落到删除顺延后的相邻项，而不是越界/悬空。
        assert_eq!(
            preview_index_after_refresh(
                0,
                Some("a"),
                &[true, true],
                &ids(&["b", "c"]),
                &[true, true],
            ),
            Some(0)
        );
        assert_eq!(
            preview_index_after_refresh(
                1,
                Some("b"),
                &[true, true],
                &ids(&["a"]),
                &[true],
            ),
            Some(0)
        );
        // 没有可预览项：返回 None，调用方必须立即关闭预览。
        assert_eq!(
            preview_index_after_refresh(
                0,
                Some("a"),
                &[true],
                &ids(&["article"]),
                &[false],
            ),
            None
        );
        // 旧状态没有 item_id 时仍按下标兜底。
        assert_eq!(
            preview_index_after_refresh(0, None, &[true], &ids(&["a"]), &[true]),
            Some(0)
        );
    }

    #[test]
    fn original_request_is_not_retried_after_failure() {
        assert!(original_needs_request(false, false, false));
        assert!(!original_needs_request(true, false, false));
        assert!(!original_needs_request(false, true, false));
        assert!(!original_needs_request(false, false, true));
    }

    #[test]
    fn single_archived_item_selected_via_sel_item_can_unarchive() {
        // 单选走 Job::Item：只填 sel_item，sel_items 为空；在「标签 / 文件夹 / 搜索」
        // 等非归档视图里按 E，必须识别为「已归档」并发起取消归档。
        let selected = ids(&["cap_a"]);
        let known = vec![("cap_a".to_string(), ItemStatus::Archived)];
        assert!(selection_all_archived(&selected, &known, false));
    }

    #[test]
    fn single_filed_item_is_archived() {
        let selected = ids(&["cap_a"]);
        let known = vec![("cap_a".to_string(), ItemStatus::Filed)];
        assert!(!selection_all_archived(&selected, &known, false));
    }

    #[test]
    fn mixed_selection_archives_unless_all_archived() {
        let selected = ids(&["cap_a", "cap_b"]);
        let known = vec![
            ("cap_a".to_string(), ItemStatus::Archived),
            ("cap_b".to_string(), ItemStatus::Filed),
        ];
        assert!(!selection_all_archived(&selected, &known, false));
    }

    #[test]
    fn unknown_status_falls_back_to_current_view() {
        let selected = ids(&["cap_a"]);
        assert!(selection_all_archived(&selected, &[], true));
        assert!(!selection_all_archived(&selected, &[], false));
    }
}

#[cfg(test)]
mod nav_legacy_tests {
    use super::NavSel;

    #[test]
    fn saved_unfiled_nav_falls_back_to_all_with_filter() {
        // 旧版配置若保存了 Unfiled：回退到「全部」，并自动勾选「未分类」。
        let (nav, uncategorized, untagged) =
            NavSel::from_saved_label("Unfiled").expect("旧导航名应可识别");
        assert!(matches!(nav, NavSel::All));
        assert!(uncategorized);
        assert!(!untagged);
        // 中文旧值与大小写变体同样安全。
        let (nav, uncategorized, _) =
            NavSel::from_saved_label(" 未分类 ").expect("中文旧值应可识别");
        assert!(matches!(nav, NavSel::All));
        assert!(uncategorized);
    }

    #[test]
    fn saved_untagged_nav_falls_back_to_all_with_filter() {
        let (nav, uncategorized, untagged) =
            NavSel::from_saved_label("untagged").expect("旧导航名应可识别");
        assert!(matches!(nav, NavSel::All));
        assert!(!uncategorized);
        assert!(untagged);
    }

    #[test]
    fn legacy_enum_navs_normalize_to_all() {
        let (nav, uncategorized, untagged) = NavSel::Uncategorized.normalize_legacy();
        assert!(matches!(nav, NavSel::All));
        assert!(uncategorized && !untagged);
        let (nav, uncategorized, untagged) = NavSel::Untagged.normalize_legacy();
        assert!(matches!(nav, NavSel::All));
        assert!(!uncategorized && untagged);
    }

    #[test]
    fn current_navs_and_unknown_labels_are_safe() {
        let (nav, uncategorized, untagged) = NavSel::Inbox.normalize_legacy();
        assert!(matches!(nav, NavSel::Inbox));
        assert!(!uncategorized && !untagged);
        assert!(NavSel::from_saved_label("no-such-nav").is_none());
    }
}
