#![recursion_limit = "2048"]
// Windows release（含开发版 release 构建）必须用 GUI 子系统：否则双击会附带控制台黑窗。
// debug/cargo run 保留控制台，方便本地看日志；CLI 不受影响。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! Fullfold（tuxia）界面。
//!
//! 桌面（GPUI 原生后端）与网页演示（GPUI wasm 后端）共用同一套界面代码：
//! 所有 backend 调用走 `bg` 后台执行器，UI 只收发消息；
//! 全出血 Resurf 风格三栏布局 + 跨平台原生适配 + 完整拖拽归类/右键菜单/快捷键/高清预览闭环。
//! 平台只读能力（文件系统、SQLite、原生 WebView、自动更新、本地桥）在
//! `target_family = "wasm"` 下替换为内存实现或安全空桩，界面代码两侧一致。

mod api;
#[doc(hidden)]
pub mod bg;
mod boot_perf;
mod clipboard;
#[cfg(feature = "devtools")]
mod devtools;
mod edition;
mod extension_version;
mod fake;
mod hover_intent;
mod hotkey;
mod image_cache;
mod inspector_pref;
mod logging;
mod macos_reopen;
mod math;
mod motion;
mod native_glass;
mod overlay_pos;
mod palette;
mod pick;
mod platform;
#[doc(hidden)]
pub mod quiet_cli;
mod quicklook_blur;
mod quicklook_glass;
mod reader_frames;
mod reader_images;
mod settings;
#[doc(hidden)]
pub mod snapshot_webview;
mod update;
mod update_install;
mod ui;
#[cfg(target_family = "wasm")]
pub mod web;
#[cfg(target_family = "wasm")]
mod web_demo;
#[cfg(target_family = "wasm")]
mod web_scene;
mod version;
mod video_bridge;
mod video_extras;
mod video_intake;
mod whats_new;
mod window_state;

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

use chrono::Local;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::scroll::ScrollbarHandle;
use gpui_kit::component::{h_flex, v_flex, Theme, ThemeMode, VirtualListScrollHandle};
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder;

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
pub(crate) const BOTTOM_SAFE_H: f32 = 72.0;
/// 就地搜索输入去抖毫秒数；面板另有自己的去抖常量。
pub(crate) const SEARCH_DEBOUNCE_MS: u64 = 160;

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

/// 图库空白区按下后拖出的框选状态（坐标均为窗口坐标）。
#[derive(Clone)]
pub(crate) struct MarqueeState {
    /// 鼠标按下的起点。
    pub start: Point<Pixels>,
    /// 当前鼠标位置。
    pub current: Point<Pixels>,
    /// 网格视口（承接按下的容器）的窗口矩形。
    pub bounds: Bounds<Pixels>,
    /// 已越过拖拽阈值、选框正在生效。
    pub active: bool,
}

/// 框选拖拽载荷：只作类型标记，真实坐标在 `AppView::marquee` 里维护。
#[derive(Clone, Copy)]
pub(crate) struct MarqueeDrag;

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

/// 落盘失败后的补偿任务：改色是唯一先改 UI 再写盘的操作，失败时必须重拉文件夹校正乐观值。
fn folder_resync_job_after_failure(what: &str, scope: ScopeFilter) -> Option<Job> {
    (what == "set_folder_color").then_some(Job::Folders(Some(scope)))
}

/// 文件夹图标色：优先自定义色，找不到文件夹时按 id 哈希回退。
fn folder_tint_for(folders: &[Folder], id: &str) -> Hsla {
    folders
        .iter()
        .find(|f| f.id == id)
        .map(|f| crate::palette::folder_tint(f.color.as_deref(), id))
        .unwrap_or_else(|| crate::palette::folder_tint(None, id))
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
    Highlighted,
    Uncategorized,
    Untagged,
    Tag(String),
    Folder(String),
    Trash,
    /// 图像空间里的某个已导入 Quiet 仓库（只读浏览，不属于图库条目）。
    QuietRepo(String),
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
            // 「收藏 / 星标」导航已从界面移除，旧配置安全回退到「全部」。
            "favorites" | "starred" | "星标" => Some((NavSel::All, false, false)),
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
    conds: Conditions,
}

/// 就地筛选的唯一条件状态：所有入口（筛选弹层 / 侧栏标签与文件夹 /
/// 信息栏色带 / 格式筛选）都写这一份，条件条按它渲染、清除也只有一处。
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Conditions {
    pub tags: Vec<String>,
    pub folders: Vec<FolderId>,
    pub kinds: Vec<ItemKind>,
    pub colors: Vec<String>,
    pub exts: Vec<String>,
    pub uncategorized: bool,
    pub untagged: bool,
}

impl Conditions {
    pub fn is_empty(&self) -> bool {
        self.tags.is_empty()
            && self.folders.is_empty()
            && self.kinds.is_empty()
            && self.colors.is_empty()
            && self.exts.is_empty()
            && !self.uncategorized
            && !self.untagged
    }

    /// 芯片数量（不含搜索词），空态与入口角标用它。
    pub fn count(&self) -> usize {
        self.tags.len()
            + self.folders.len()
            + self.kinds.len()
            + self.colors.len()
            + self.exts.len()
            + usize::from(self.uncategorized)
            + usize::from(self.untagged)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }

    pub fn has_folder(&self, id: &str) -> bool {
        self.folders.iter().any(|f| f == id)
    }

    /// 去重开关：返回 true 表示加入，false 表示移除。
    pub fn toggle_tag(&mut self, tag: &str) -> bool {
        toggle_in(&mut self.tags, tag)
    }

    pub fn toggle_folder(&mut self, id: &str) -> bool {
        toggle_in(&mut self.folders, id)
    }

    pub fn toggle_kind(&mut self, kind: ItemKind) -> bool {
        if let Some(pos) = self.kinds.iter().position(|k| *k == kind) {
            self.kinds.remove(pos);
            false
        } else {
            self.kinds.push(kind);
            true
        }
    }

    pub fn toggle_color(&mut self, hex: &str) -> bool {
        toggle_in(&mut self.colors, hex)
    }

    pub fn toggle_ext(&mut self, ext: &str) -> bool {
        toggle_in(&mut self.exts, ext)
    }
}

/// 字符串向量的去重开关；抽出来让标签/文件夹/颜色/格式共用同一语义并可单测。
fn toggle_in(list: &mut Vec<String>, item: &str) -> bool {
    if let Some(pos) = list.iter().position(|x| x == item) {
        list.remove(pos);
        false
    } else {
        list.push(item.to_string());
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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

    /// 侧栏主题钮的下一个目标档位：跳过与当前实际外观相同的档位。
    ///
    /// 深色系统下当前为「深色」时，下一档「跟随系统」仍是深色，旧循环会让
    /// 第一次点击毫无视觉变化（Mac 用户实测「点两次才切换」）。这里保证每次
    /// 点击都落到视觉上不同的档位；「跟随系统」仍可在设置里显式选择。
    fn next_visible(self, dark_now: bool, system_dark: bool) -> ThemePref {
        let order = [ThemePref::Light, ThemePref::Dark, ThemePref::System];
        let start = order.iter().position(|pref| *pref == self).unwrap_or(0);
        for step in 1..=order.len() {
            let candidate = order[(start + step) % order.len()];
            let candidate_dark = match candidate {
                ThemePref::Light => false,
                ThemePref::Dark => true,
                ThemePref::System => system_dark,
            };
            if candidate_dark != dark_now {
                return candidate;
            }
        }
        order[(start + 1) % order.len()]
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
    /// 阅读区顶栏「··· 更多」：离线快照、复制 Markdown/HTML。信息面板开关只在阅读顶栏。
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

/// 库内素材拖拽载荷：单选或多选整组拖到侧栏文件夹 / 标签 / 回收站。
#[derive(Clone)]
pub(crate) struct DragItems {
    pub ids: Vec<ItemId>,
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
    /// 预览原点锚定在源元素原点；文字幽灵用按压偏移把它挪到光标旁。
    pub pad: Point<Pixels>,
}

impl Render for DragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.body()
    }
}

impl DragGhost {
    fn body(&mut self) -> impl IntoElement {
        let mut pill = h_flex()
            .relative()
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
            .child(self.label.clone());
        #[cfg(feature = "devtools")]
        {
            pill = pill.child(crate::devtools::drag_ghost_probe());
        }
        div().pl(self.pad.x).pt(self.pad.y).child(pill)
    }
}

/// 素材拖拽幽灵几何：幽灵取源盒的 90% 并在盒内居中（四周各内缩 5%）。
/// gpui-pre 把预览左上角锚定在源元素原点，因此该内缩让幽灵正好覆盖源盒
/// 中央 90% 区域，按压点在幽灵内的相对位置全程不变，起拖无跳变、移动跟手。
/// 图库图片本体幽灵与剪藏卡片幽灵共用这一套锚点。
pub(crate) fn drag_ghost_geometry(src_w: f32, src_h: f32) -> (f32, f32, f32, f32) {
    (src_w * 0.9, src_h * 0.9, src_w * 0.05, src_h * 0.05)
}

/// 文字幽灵的贴光标偏移：左上角落在按压点右下 (16, 8)。
/// 预览原点=源元素原点，故内缩 = 按压点在元素内的偏移 + 该常量；
/// 移动时幽灵与光标保持恒定相对位置。
pub(crate) fn drag_pill_pad(cursor: Point<Pixels>) -> Point<Pixels> {
    cursor + point(px(16.), px(8.))
}

/// 剪藏卡片幽灵的封面条高度占比：只有「有封面且缩略图就绪」才画封面条，
/// 否则整张幽灵退化为标题卡（封面占比 0）。
pub(crate) fn card_ghost_cover_frac(
    has_cover: bool,
    thumb_ready: bool,
    cover_h: f32,
    card_h: f32,
) -> f32 {
    if has_cover && thumb_ready && card_h > 0.0 {
        (cover_h / card_h).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// 拖拽幽灵统一圆角（逻辑 px）：剪藏卡片幽灵、封面裁切与图库图片本体幽灵
/// 都按这一个半径绘制，保证拖起来的观感与普通卡片一致（四角必须是圆的）。
pub(crate) const DRAG_GHOST_RADIUS: f32 = 10.;

/// 剪藏卡片拖拽幽灵：一张缩小版文章卡片（封面缩略图 + 两行标题 + 来源·时间）。
/// 与图库图片本体幽灵共用 `drag_ghost_geometry` 锚点，起拖无跳变、移动跟手。
pub(crate) struct DragCardGhost {
    /// 可见幽灵尺寸（原卡片 × 0.9）
    pub w: f32,
    pub h: f32,
    /// 补偿位移：让幽灵居中覆盖原卡片在源元素盒中的位置
    pub pad_x: f32,
    pub pad_y: f32,
    pub radius: f32,
    /// 封面条占幽灵高度的比例；0 = 无封面标题卡
    pub cover_frac: f32,
    pub thumb: Option<PathBuf>,
    pub body_bg: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub badge: Hsla,
    pub shadow: Hsla,
    pub title: String,
    pub meta: String,
    pub count: usize,
    /// 缩略图走有界缓存，拖拽时也不碰全局无界资产缓存。
    pub image_cache: Entity<image_cache::BudgetedImageCache>,
}

impl Render for DragCardGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.body()
    }
}

impl DragCardGhost {
    fn body(&mut self) -> impl IntoElement {
        let cover_h = self.h * self.cover_frac;
        let mut card = v_flex()
            .relative()
            .w(px(self.w))
            .h(px(self.h))
            .rounded(px(self.radius))
            .bg(self.body_bg)
            .border_1()
            .border_color(self.border)
            .overflow_hidden()
            .shadow(vec![BoxShadow {
                color: self.shadow,
                offset: point(px(0.), px(6.)),
                blur_radius: px(20.),
                spread_radius: px(0.),
                inset: false,
            }]);
        if let Some(path) = self.thumb.as_ref().filter(|_| cover_h > 0.5) {
            card = card.child(
                div()
                    .w_full()
                    .h(px(cover_h))
                    .flex_shrink_0()
                    // 封面条与幽灵同半径的顶角；图像再按内圆角自裁，四角不留直角白边。
                    .rounded_t(px(self.radius))
                    .overflow_hidden()
                    .child(
                        crate::ui::widgets::asset_img(path.as_path())
                            .size_full()
                            .rounded_t(px(crate::palette::inner_border_radius(self.radius, 1.0)))
                            .object_fit(ObjectFit::Cover)
                            .image_cache(&self.image_cache),
                    ),
            );
        }
        card = card.child(
            v_flex()
                .flex_1()
                .min_h(px(0.))
                .px(px(8.))
                .py(px(6.))
                .gap(px(2.))
                .justify_between()
                .child(
                    div()
                        .text_size(px(11.5))
                        .line_height(relative(1.3))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(self.text)
                        .line_clamp(2)
                        .child(self.title.clone()),
                )
                .child(
                    h_flex()
                        .gap(px(4.))
                        .items_center()
                        .min_w(px(0.))
                        .child(ui::widgets::icon_el(IconName::Globe, 9.5, self.muted))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(self.muted)
                                .text_ellipsis()
                                .child(self.meta.clone()),
                        ),
                ),
        );
        if self.count > 1 {
            card = card.child(
                div()
                    .absolute()
                    .top(px(6.))
                    .right(px(6.))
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
        #[cfg(feature = "devtools")]
        {
            card = card.child(crate::devtools::drag_ghost_probe());
        }
        div().pl(px(self.pad_x)).pt(px(self.pad_y)).child(card)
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
        self.body()
    }
}

impl DragThumbGhost {
    fn body(&mut self) -> impl IntoElement {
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
                    crate::ui::widgets::asset_img(p.as_path())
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
        #[cfg(feature = "devtools")]
        {
            box_el = box_el.child(crate::devtools::drag_ghost_probe());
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
    /// 侧栏「文件夹 +」菜单：新建文件夹 / 导入 Quiet 仓库…。
    FolderAdd,
    /// Quiet 仓库条目右键：只提供「移除此仓库」（仅移除引用，不删 Quiet 文件）。
    QuietRepo { id: String, name: String, path: String },
    /// Quiet 图库图片：菜单只提供「导入到图库」的目标文件夹选择。
    QuietImage { abs: PathBuf, name: String },
    /// Quiet 灯箱只读菜单：在文件夹中显示 / 复制图片 / 复制路径 / 打开所属文档位置。
    QuietPreview {
        abs: PathBuf,
        name: String,
        rel: String,
    },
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

/// 预览层级：空格快看 / 内嵌详情。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreviewMode {
    QuickLook,
    Detail,
}

/// 预览原图的加载态：真实文件缺失时给兜底卡，示范库直接给色卡，绝不无限等待。
#[derive(Clone, Debug)]
pub(crate) enum PreviewAssetState {
    /// 原图（或动图首帧）就绪。`underlay` 是图库网格的 512 缩略图：原图纹理还在解码时
    /// 先由它占住主图区域（放大显示），解码出第一帧后原图无缝盖上去，
    /// 避免点开大图后先露一段灰底。
    Ready {
        path: PathBuf,
        underlay: Option<PathBuf>,
    },
    Loading,
    Missing(String),
    Placeholder,
}

/// 首帧垫底的缩略图：与主图路径不同才需要垫底（主图本身就是缩略图时跳过）。
pub(crate) fn preview_underlay(path: &std::path::Path, thumb: Option<PathBuf>) -> Option<PathBuf> {
    thumb.filter(|thumb| thumb != path)
}

/// 检查器数据是否可以跳过重载：仅当单选同一项且 `sel_item` 已是该项时。
/// 快看开/切都会重选当前项，无条件清空 `sel_item` 会让信息栏整块
/// 塌成「加载中…」再重建，表现为预览闪烁、面板跳动。
fn selection_already_loaded(selection: &[ItemId], sel_item_id: Option<&str>, target: &str) -> bool {
    selection.len() == 1 && selection[0] == target && sel_item_id == Some(target)
}

/// 灯箱关闭/切图时是否可以立刻释放图片资源：信息栏正展示同一路径时不能释放，
/// 否则纹理被 drop 后下一帧整图重新解码，预览闪烁；改由图片缓存 LRU 淘汰回收。
fn preview_release_allowed(
    inspector_preview: Option<&std::path::Path>,
    released: &std::path::Path,
) -> bool {
    inspector_preview != Some(released)
}

/// 操作完成后信息栏是否会重新展示这一项：`overlay_mode_after` 是本次操作完成后的
/// 预览层模式（关闭详情/灯箱后为 None），且检查器命中的仍是同一项。
/// 释放判定必须按操作完成后的状态计算，否则详情关闭时会把即将重新展示的纹理 drop 掉。
fn inspector_shows_after_action(
    overlay_mode_after: Option<PreviewMode>,
    action_item: &str,
    sel_item_id: Option<&str>,
) -> bool {
    crate::ui::inspector::show_inspector_preview(overlay_mode_after) && sel_item_id == Some(action_item)
}

/// 灯箱内切图（仅 QuickLook）是否保留检查器旧内容：先保留到新条目回包再替换
/// （stale-while-revalidate），避免每切一张都塌成「加载中…」；其余场景照旧先清空。
fn selection_keeps_stale_content(overlay_mode: Option<PreviewMode>) -> bool {
    matches!(overlay_mode, Some(PreviewMode::QuickLook))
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
}

/// 单图灯箱的宿主：阅读器正文图片挂在文章条目与呈现方式上，Quiet 图库图片挂在只读视图上。
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum ImagePreviewAnchor {
    /// 阅读器正文图片（纯净 / 快照共用）：切文章或切换呈现后灯箱立即作废。
    Reader {
        item_id: ItemId,
        mode: ui::reader_pane::ReaderViewMode,
    },
    /// Quiet 图库图片：离开 Quiet 图库视图后灯箱立即作废。
    QuietGallery,
}

/// 单图灯箱状态（点图打开；缩放/拖动/Esc 关闭；不做上一张/下一张）。
pub(crate) struct ImagePreview {
    /// 打开时所在的宿主；宿主失效后灯箱立即关闭。
    pub anchor: ImagePreviewAnchor,
    /// 本地原始图片（或动图的静态首帧缩略图）。
    pub path: PathBuf,
    /// 打开时读出的原始像素宽高；SVG 等解不出尺寸时按适配框等比展示。
    pub img_size: Option<(f32, f32)>,
    pub zoom: f32,
    pub pan: Point<Pixels>,
    pub drag: Option<Point<Pixels>>,
    pub dragged: bool,
    /// Ctrl/Cmd+0 的「实际大小」状态；false = 适应窗口。
    pub actual: bool,
    pub anim: Tween,
    pub closing: bool,
    /// Quiet 图库图片：在 `quiet_flat` 中的下标（支持上一张/下一张与信息栏归属）。
    pub quiet_index: Option<usize>,
    /// Quiet 灯箱只读信息栏是否展开。
    pub info_open: bool,
}

/// 灯箱图片的原始像素尺寸；SVG / 解码失败返回 None（由渲染层按适配框兜底）。
fn preview_pixel_size(path: &std::path::Path) -> Option<(f32, f32)> {
    image::image_dimensions(path)
        .ok()
        .map(|(w, h)| (w as f32, h as f32))
        .filter(|(w, h)| *w >= 1.0 && *h >= 1.0)
}

/// 删除预览中的第 `removed` 项后，预览应停在哪一项（返回删除后的下标；`None` = 无可看项）。
///
/// 优先顺延到下一条可预览素材（列表整体前移一位），没有则回退上一条。
/// `previewable` 与 `items` 等长：只有图片参与全屏预览。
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

    /// 只读查询、不刷新 LRU 顺序：供「能否释放」判定使用，避免副作用把条目触热。
    fn peek(&self, id: &str, px: u32) -> Option<PathBuf> {
        self.entries.get(&(id.to_string(), px)).cloned()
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

/// 视频下载的界面态：进度只靠后台消息推送，界面不做任何轮询。
pub(crate) struct VideoDlUi {
    /// 与后台下载共享的取消旗标。
    pub cancel: Arc<std::sync::atomic::AtomicBool>,
    pub downloaded: u64,
    pub total: Option<u64>,
    /// `download` / `remux`。
    pub phase: &'static str,
    /// 用户已点取消，等待后台确认。
    pub cancelling: bool,
}

impl VideoDlUi {
    /// 0–100 的整数百分比；总量未知时为 `None`。
    pub(crate) fn percent(&self) -> Option<u64> {
        self.total
            .filter(|total| *total > 0)
            .map(|total| (self.downloaded.saturating_mul(100) / total).min(100))
    }
}

/// 设置页「视频下载引擎」单次安装的界面态。
pub(crate) struct VideoEngineInstallUi {
    pub tool: fullfold_core::video::EngineTool,
    /// `download` / `verify` / `extract` / `retry`。
    pub stage: &'static str,
    pub downloaded: u64,
    pub total: Option<u64>,
}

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
    pub clip_focus_mode: bool,
    pub clip_reader: Option<ui::reader_pane::ClipReaderState>,
    /// 阅读区「网页快照」的原生内嵌 WebView 宿主（懒创建，空闲 30s 释放）。
    pub snapshot_webview: snapshot_webview::SnapshotHost,
    pub quiet_dialog: Option<ui::quiet_modal::QuietExportDialog>,
    /// Quiet 版本历史弹窗。
    pub quiet_versions: Option<ui::quiet_versions_modal::QuietVersionsDialog>,
    /// 启动扫描发现的失联 Quiet 文档（运行时状态，不落盘）。
    pub quiet_lost: HashSet<ItemId>,
    /// 本机没有 quiet CLI（启动扫描报告）；入口显示不可用提示。
    pub quiet_cli_missing: bool,
    /// 本轮启动扫描新存的版本数，扫描结束一次性提示。
    pub quiet_scan_versions: usize,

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
    /// 输入去抖：到期后才发查询（芯片点击等显式动作立即查询）。
    pub search_debounce_at: Option<Instant>,
    /// 最近一次真正发查询时的搜索词，去抖到期用它判断是否需要再查。
    pub last_query_text: String,
    /// 唯一的就地筛选条件状态（标签 / 文件夹 / 类型 / 颜色 / 格式 / 整理状态）。
    pub conds: Conditions,
    pub hist: Vec<NavSnap>,
    pub hist_ix: usize,
    /// 打开库后的首屏落点待定（计数回来后决定 收件箱 / 全部）。
    pub landing_pending: bool,
    pub tags_expanded: bool,
    pub collapsed_folders: HashSet<FolderId>,

    /// Ctrl+K 全局搜索面板。
    pub search_panel: Option<ui::search_panel::SearchPanel>,
    /// 面板打开条目后等待列表查询落地，按 id 打开。
    pub pending_panel_open: Option<ItemId>,
    /// 面板正文命中点击后要定位的词；打开剪藏阅读器时消费。
    pub pending_panel_find: Option<String>,
    /// 会话内最近搜索（不持久化）。
    pub panel_recents: Vec<String>,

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
    /// 图库框选：本次空白区按下后拖出的选框；None 表示未在框选。
    pub marquee: Option<MarqueeState>,
    /// 空白区按下时的锚点与组合键基线；拖拽真正开始时转成 `marquee`。
    pub marquee_anchor: Option<(Point<Pixels>, Vec<ItemId>)>,
    pub sidebar_w: f32,
    pub clip_feed_w: f32,
    pub pane_drag: Option<PaneDrag>,
    pub sidebar_spring: Spring,
    pub inspector_spring: Spring,
    pub sidebar_collapsed: bool,
    /// 检查器状态机：图库与剪藏各自记住展开/收起偏好。
    pub inspector_state: inspector_pref::InspectorState,

    /// 仅 devtools 构建：状态文件 / 命令文件 / 矩形探针枢纽。
    #[cfg(feature = "devtools")]
    pub devtools_hub: devtools::DevHub,
    /// 仅 devtools 构建：最近一帧的窗口缩放因子（写状态文件用）。
    #[cfg(feature = "devtools")]
    pub dev_scale: f32,
    /// 仅 devtools 构建：界面状态已变化、待触发一次节流状态重写。
    #[cfg(feature = "devtools")]
    pub dev_dirty: bool,
    /// 仅 devtools 构建：阅读正文列表最近一次滚动回调的首个可见块下标。
    #[cfg(feature = "devtools")]
    pub dev_toc_scroll_start: Option<usize>,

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
    /// 「剪藏 | 图像」分段共享滑块相位：0 = 剪藏，1 = 图像；切换空间时从当前位置重定向。
    pub space_slide: Tween,
    /// Quiet 仓库行悬停微动效：逐行补间（键 = 侧栏行 key，值 0..=1，180ms ease-out）。
    /// 只驱动图标上浮与品牌色叠层；行离开动画播完即回收。
    pub quiet_hover_tweens: HashMap<String, Tween>,
    /// 首次导入的仓库行入场：repo id + 0→1 进度；播完即清空，重开不再入场。
    pub quiet_enter: Option<(String, Tween)>,
    /// 仅 devtools：把微动效冻结在指定进度用于逐帧取证；正常运行为空。
    pub quiet_motion_hold: crate::motion::QuietMotionHold,
    /// 阅读器「纯净阅读 | 网页快照」分段共享滑块相位：0 = 纯净，1 = 快照。
    pub reader_seg_slide: SegSlide,
    /// 设置弹窗四处分段共享滑块相位（段单位：idx/(N-1)）：
    /// 主题外观（3 段）、默认打开空间（2 段）、行距（3 段）、版心宽度（3 段）。
    pub settings_theme_slide: SegSlide,
    pub settings_space_slide: SegSlide,
    pub settings_lh_slide: SegSlide,
    pub settings_rw_slide: SegSlide,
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
    /// 快照正文图片灯箱（与 QuickLook 同款缩放交互，单图，不联动图库列表）。
    pub image_preview: Option<ImagePreview>,
    /// Quiet 图库：已导入仓库列表（侧栏条目来源）、当前所处仓库、行模型与缩略图缓存。
    pub quiet_gallery: ui::quiet_gallery_view::QuietGalleryPhase,
    pub quiet_gallery_root: Option<PathBuf>,
    pub quiet_gallery_pending: bool,
    /// 已导入侧栏的 Quiet 仓库（与 settings.quiet_repos 同步持久化）。
    pub quiet_repos: Vec<ui::quiet_gallery_view::QuietRepo>,
    /// 已扫描过仓库的图片计数（侧栏行用；切走不丢，换库时重建）。
    pub quiet_repo_counts: HashMap<String, usize>,
    /// 当前扫描结果对应的仓库 id；切仓库后旧结果据此丢弃。
    pub quiet_loaded_repo: Option<String>,
    /// 平铺视图的图片序列（跨文档去重后按文件名/路径稳定排序）。
    quiet_flat: Rc<Vec<fullfold_core::quiet_gallery::QuietImage>>,
    /// 仓库选择器弹窗（+ 菜单 → 导入 Quiet 仓库…）。
    pub quiet_repo_picker: Option<ui::quiet_repo_picker::QuietRepoPicker>,
    /// 最近一次扫描耗时与缓存命中（性能取证用）。
    pub quiet_scan_ms: u64,
    pub quiet_cache_used: bool,
    /// 正在进行的扫描的取消开关（仓库 id + 标志）；重新扫描 / 手动取消 / 离开视图时置位。
    quiet_scan_cancel: Option<(String, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
    /// 最近一次取消来自「离开 Quiet 视图」：回到视图时应自动重扫；手动取消则不重扫。
    quiet_cancel_auto: bool,
    /// 扫描进度（仅扫描期间有意义，后台 150ms 节流上报）。
    pub quiet_scan_progress: Option<fullfold_core::quiet_gallery::ScanProgress>,
    /// 平铺顺序图片 → 所属文档（rel → 文档相对路径；未归类不在此表）。
    pub quiet_owners: HashMap<String, String>,
    quiet_epoch: u64,
    /// Quiet 布局键：(视图模式, 列数, 世代, tile 宽度×2)。
    quiet_layout_key: (u8, usize, u64, u32),
    quiet_rows: Rc<Vec<ui::quiet_gallery_view::QuietFlatRow>>,
    quiet_sizes: Rc<Vec<Size<Pixels>>>,
    quiet_scroll: VirtualListScrollHandle,
    quiet_thumbs: ui::quiet_gallery_view::QuietThumbCache,
    /// 灯箱刚打开：等下一帧把键盘焦点收回 GPUI（原生 WebView 被隐藏后 Esc 才能到达）。
    snapshot_preview_focus_pending: bool,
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
    /// 启动时读到的按浏览器插件上报（桥未启动时设置页仍有内容可展示）。
    pub extension_reports: Vec<fullfold_bridge::ExtensionBrowserReport>,
    /// 文章卡元数据缓存；`None` 表示加载失败（不再重试）。
    pub article_meta: HashMap<ItemId, Option<ArticleMeta>>,
    pub article_meta_pending: HashSet<ItemId>,
    /// 视频下载界面态（按条目 ID，跨条目切换保留）。
    pub video_dl: HashMap<ItemId, VideoDlUi>,
    /// 视频下载失败原因（按条目 ID；重试或成功时清除）。
    pub video_dl_fail: HashMap<ItemId, String>,
    /// 设置 → 连接 页的视频引擎状态：进入页面检测一次，`None` 表示检测中。
    pub video_engines: Option<std::result::Result<bg::VideoEnginesReport, String>>,
    /// 正在进行的引擎安装（同时只允许一个）。
    pub video_engine_install: Option<VideoEngineInstallUi>,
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

    /// 软件更新状态（检查 / 下载校验 / 安装 / 重启）。
    pub update_state: update::State,
    /// 侧栏底部「新版本亮点」卡片是否可见（一次性、不持久化）。
    pub whats_new_open: bool,
    /// 更新卡内部滚动位置：用于按真实溢出/触底动态显示底部渐隐。
    pub whats_new_scroll: ScrollHandle,
    /// 更新卡是否已完成首帧高度测量（测量后补一帧，决定初始渐隐）。
    pub whats_new_measured: bool,
    /// 设置「版本历史」里当前展开的版本卡；`None` 表示全部收起。
    pub version_history_open: Option<&'static str>,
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
    /// 开发版测试样例自动播种状态（devtools 状态文件 / E2E 等待用）。
    #[cfg(any(fullfold_dev_edition, feature = "devtools"))]
    dev_samples_state: &'static str,
}

/// 下载线程 → 界面的事件：进度/校验事件与最终结果共用一条通道。
enum UpdateDownloadMsg {
    Event(update::DownloadEvent),
    Done(std::result::Result<PathBuf, String>),
}

/// devtools / 截图专用：用 `FULLFOLD_UPDATE_SCENE` 把胶囊钉在某个状态，
/// 不联网、不安装，仅用于核对浅色/深色下的视觉与遮挡。
#[cfg(feature = "devtools")]
fn demo_update_state() -> Option<update::State> {
    let scene = std::env::var("FULLFOLD_UPDATE_SCENE").ok()?;
    let offer = update::Offer {
        version: "0.0.4".to_string(),
        tag: "v0.0.4".to_string(),
        asset: update::Asset {
            name: "Fullfold-v0.0.4-windows-x64-setup.exe".to_string(),
            url: "https://example.invalid/setup.exe".to_string(),
            size: Some(41_943_040),
        },
        sums_url: "https://example.invalid/SHA256SUMS.txt".to_string(),
        notes: None,
        page_url: None,
    };
    match scene.trim().to_ascii_lowercase().as_str() {
        "available" => Some(update::State::Available(offer)),
        "downloading" => Some(update::State::Downloading {
            offer,
            received: 20_971_520,
            total: Some(41_943_040),
        }),
        "verifying" => Some(update::State::Verifying { offer }),
        "installing" => Some(update::State::Installing {
            version: "0.0.4".to_string(),
            path: PathBuf::from("C:/Users/alice/AppData/Local/Temp/fullfold-updates/Fullfold-v0.0.4-windows-x64-setup.exe"),
        }),
        "restarting" => Some(update::State::Restarting {
            version: "0.0.4".to_string(),
        }),
        "failed" => Some(update::State::InstallFailed {
            version: "0.0.4".to_string(),
            path: PathBuf::from("C:/Users/alice/AppData/Local/Temp/fullfold-updates/Fullfold-v0.0.4-windows-x64-setup.exe"),
            message: "安装程序返回错误（代码 5），可能被系统拦截或文件被占用".to_string(),
        }),
        _ => None,
    }
}

impl AppView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let bg = Bg::start();
        let settings = settings::load();
        // 启动提示要在桥启动前就能判定：先读上次会话按浏览器记录（只含版本与时间）。
        let extension_reports = extension_version::load_reports();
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
        let inspector_state = inspector_pref::InspectorState::for_space(
            settings.gallery_inspector_open,
            settings.clips_inspector_open,
            space,
        );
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
                        // 去抖后再查询：连续击键只发最后一拍，芯片点击等显式动作不等去抖。
                        this.search_debounce_at = Some(Instant::now());
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => {
                    if this.search_debounce_at.take().is_some() {
                        this.request_query(true);
                    }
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

        #[cfg(feature = "devtools")]
        let demo_update = demo_update_state();
        #[cfg(not(feature = "devtools"))]
        let demo_update: Option<update::State> = None;
        let demo_update_active = demo_update.is_some();
        // 设置弹窗四处分段滑块的初始相位与当前偏好一致（不播动画）。
        let (seg_theme, seg_space, seg_lh, seg_rw) = ui::settings_modal::settings_seg_phases(
            theme_pref,
            space,
            settings.reader_line_height,
            &settings.reader_width,
        );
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
            clip_focus_mode: false,
            clip_reader: None,
            snapshot_webview: snapshot_webview::SnapshotHost::new(),
            quiet_dialog: None,
            quiet_versions: None,
            quiet_lost: HashSet::new(),
            quiet_cli_missing: false,
            quiet_scan_versions: 0,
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
            search_debounce_at: None,
            last_query_text: String::new(),
            conds: Conditions::default(),
            hist: Vec::new(),
            hist_ix: 0,
            landing_pending: false,
            tags_expanded: false,
            collapsed_folders: HashSet::new(),
            search_panel: None,
            pending_panel_open: None,
            pending_panel_find: None,
            panel_recents: Vec::new(),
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
            marquee: None,
            marquee_anchor: None,
            sidebar_w,
            clip_feed_w,
            pane_drag: None,
            sidebar_spring: Spring::new(if settings.sidebar_collapsed { 0.0 } else { sidebar_w }),
            inspector_spring: Spring::new(inspector_state.target_width()),
            sidebar_collapsed: settings.sidebar_collapsed,
            inspector_state,
            #[cfg(feature = "devtools")]
            devtools_hub: devtools::DevHub::default(),
            #[cfg(feature = "devtools")]
            dev_scale: 1.0,
            #[cfg(feature = "devtools")]
            dev_dirty: false,
            #[cfg(feature = "devtools")]
            dev_toc_scroll_start: None,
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
            space_slide: Tween::new(if space == AppSpace::Clips { 0.0 } else { 1.0 }),
            quiet_hover_tweens: HashMap::new(),
            quiet_enter: None,
            quiet_motion_hold: crate::motion::QuietMotionHold::default(),
            reader_seg_slide: SegSlide::new(0.0),
            settings_theme_slide: SegSlide::new(seg_theme),
            settings_space_slide: SegSlide::new(seg_space),
            settings_lh_slide: SegSlide::new(seg_lh),
            settings_rw_slide: SegSlide::new(seg_rw),
            loading: DelayedLoading::new(),
            card_exit: CardExitTracker::new(),
            deferred_query: None,
            view_gen: 0,
            load_error: None,
            dialog: None,
            overlay: None,
            image_preview: None,
            quiet_gallery: ui::quiet_gallery_view::QuietGalleryPhase::Hidden,
            quiet_gallery_root: None,
            quiet_gallery_pending: false,
            quiet_repos: {
                let mut repos = Vec::with_capacity(settings.quiet_repos.len());
                for repo in &settings.quiet_repos {
                    let id = ui::quiet_gallery_view::quiet_repo_id(&repo.path);
                    if repos.iter().any(|r: &ui::quiet_gallery_view::QuietRepo| r.id == id) {
                        continue;
                    }
                    repos.push(ui::quiet_gallery_view::QuietRepo {
                        available: ui::quiet_gallery_view::quiet_repo_available(&repo.path),
                        id,
                        name: repo.name.clone(),
                        path: repo.path.clone(),
                    });
                }
                repos
            },
            quiet_repo_counts: HashMap::new(),
            quiet_loaded_repo: None,
            quiet_flat: Rc::new(Vec::new()),
            quiet_repo_picker: None,
            quiet_scan_ms: 0,
            quiet_cache_used: false,
            quiet_scan_cancel: None,
            quiet_cancel_auto: false,
            quiet_scan_progress: None,
            quiet_owners: HashMap::new(),
            quiet_epoch: 0,
            quiet_layout_key: (0, 0, 0, 0),
            quiet_rows: Rc::new(Vec::new()),
            quiet_sizes: Rc::new(Vec::new()),
            quiet_scroll: VirtualListScrollHandle::new(),
            quiet_thumbs: ui::quiet_gallery_view::QuietThumbCache::new(),
            snapshot_preview_focus_pending: false,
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
                fullfold_bridge::BridgeStatus::default(),
            )),
            extension_reports,
            article_meta: HashMap::new(),
            article_meta_pending: HashSet::new(),
            video_dl: HashMap::new(),
            video_dl_fail: HashMap::new(),
            video_engines: None,
            video_engine_install: None,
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
            update_state: demo_update.unwrap_or(update::State::Idle),
            whats_new_open: false,
            whats_new_scroll: ScrollHandle::new(),
            whats_new_measured: false,
            version_history_open: None,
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
            #[cfg(any(fullfold_dev_edition, feature = "devtools"))]
            dev_samples_state: "",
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
                true
            });
        }
        #[cfg(not(target_family = "wasm"))]
        {
            // 上次自动更新落下的结果：安装器拉起的新实例在启动时消费，成功静默、失败带回胶囊。
            // 开发版永远不参与更新，存在历史标记也不消费，避免误报。
            if !demo_update_active && !edition::current().is_dev() {
                if let Some(outcome) = update_install::consume_pending() {
                    match outcome {
                        update_install::PendingOutcome::Installed { version } => {
                            update_install::clear_install_state();
                            app.update_state = update::State::Current;
                            app.show_notice(format!("已自动更新到 v{version}"));
                        }
                        update_install::PendingOutcome::Failed {
                            version,
                            installer,
                            message,
                        } => {
                            // 失败落盘：跨会话保留原因与「重试安装」，并阻止同版本自动重试。
                            update_install::record_install_failure(&version, &installer, &message);
                            app.update_state = update::State::InstallFailed {
                                version,
                                path: installer,
                                message,
                            };
                            // 记下本次检查时间，避免失败后立刻再次自动下载；手动重试仍可。
                            app.settings.update_checked_at = Some(update::now_secs());
                            app.save_preferences();
                        }
                    }
                } else {
                    // 没有本次安装结果时恢复上次会话落盘的失败 / 待手动安装状态。
                    let persisted = update_install::load_install_state();
                    if let Some(failed) = persisted.failed {
                        app.update_state = update::State::InstallFailed {
                            version: failed.version,
                            path: failed.installer,
                            message: failed.reason,
                        };
                    } else if let Some(ready) = persisted.ready {
                        if ready.installer.is_file() {
                            app.update_state = update::State::Ready {
                                version: ready.version,
                                path: ready.installer,
                            };
                        } else {
                            // 安装包已被系统清理：不再展示死入口。
                            update_install::clear_install_state();
                        }
                    }
                }
            }
        }
        // 启动时自动检查更新：12h 节流、离线静默、性能基准模式跳过。
        app.schedule_auto_update_check(cx);
        // 浏览器插件版本：任一浏览器落后就安静提示一次（同一批版本只提示一次）。
        app.maybe_show_extension_update_hint();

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

        // 内嵌快照里的正文图片点击：同样常驻等待，收到即尝试打开单图灯箱。
        // 解析/越权/动图闸门全部在 UI 线程完成，IPC 线程只负责转发原始消息。
        let snapshot_previews = app.snapshot_webview.image_previews();
        cx.spawn(async move |this, cx| {
            while let Ok(message) = snapshot_previews.recv().await {
                let Some(src) =
                    crate::snapshot_webview::parse_image_preview_message(&message)
                else {
                    continue;
                };
                crate::snapshot_webview::trace(format!("image preview {src}"));
                let alive = this.update(cx, |this, cx| {
                    if this.open_image_preview(&src) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        // 全局捕获热键：独立线程注册 Ctrl+Alt+V，命中后在 UI 线程读剪贴板走导入管线。
        // E2E 可用 FULLFOLD_NO_HOTKEY=1 停用注册：并行实例并存时避免「被占用」提示干扰截图。
        let (hot_tx, hot_rx) = async_channel::unbounded::<hotkey::HotkeyEvent>();
        if std::env::var("FULLFOLD_NO_HOTKEY").as_deref() != Ok("1") {
            hotkey::spawn(hot_tx);
        }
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
        self.settings.clips_inspector_open = self.inspector_state.clips_open();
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
        // 分段滑块与空间同源：从当前动画位置接力到新目标（快速连点不闪跳）；
        // 系统要求减少动态效果时直接落位。
        let slide_target = if next == AppSpace::Clips { 0.0 } else { 1.0 };
        if cx.reduce_motion() {
            self.space_slide.jump(slide_target);
            self.settings_space_slide.jump(slide_target);
        } else {
            self.space_slide
                .retarget(slide_target, SEG_SLIDE_MS, Curve::EaseOut, Instant::now());
            self.settings_space_slide
                .set(slide_target, false, Instant::now());
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        // 切空间立刻释放网页快照 WebView，不等待空闲计时。
        self.snapshot_webview.destroy();
        self.clip_focus_mode = false;
        self.context_menu = None;
        self.popup = None;
        self.hover_intent.reset();
        // 剪藏与图库的文件夹和标签互相隔离，切换空间时重置跨空间的导航与筛选
        if matches!(
            self.nav,
            NavSel::Unread
                | NavSel::Highlighted
                | NavSel::Folder(_)
                | NavSel::Tag(_)
                | NavSel::QuietRepo(_)
        ) {
            self.nav = NavSel::All;
        }
        // 条件是单一状态：切空间一并清空（芯片条随之消失，不会出现不可清除的空列表）。
        self.conds.clear();
        // 两个空间都回到各自的偏好状态；切空间不写偏好。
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

    /// 顶部浮层行（回收站横幅 / 条件条）各自的逻辑高度；两行可上下叠放。
    fn overlay_banner_heights(&self) -> Vec<f32> {
        let mut hs = Vec::new();
        if self.nav == NavSel::Trash {
            hs.push(34.0);
        }
        if self.has_active_filters() {
            hs.push(30.0);
        }
        hs
    }

    /// 浮层起始 y：默认 52；剪藏搜索栏展开时搜索栏占据 52..86，整体下移一行。
    fn overlay_banner_top(&self) -> f32 {
        if self.space == AppSpace::Clips && self.search_open {
            92.0
        } else {
            52.0
        }
    }

    /// 浮层最底边；无浮层返回 None。
    fn overlay_banner_bottom(&self) -> Option<f32> {
        let hs = self.overlay_banner_heights();
        if hs.is_empty() {
            return None;
        }
        let mut y = self.overlay_banner_top();
        for (ix, h) in hs.iter().enumerate() {
            if ix > 0 {
                y += 6.0;
            }
            y += h;
        }
        Some(y)
    }

    /// 画廊内容区在 TOP_SAFE_H 之外再让出的高度（单行 42，双行随时间增长）。
    pub fn top_banner_extra(&self) -> f32 {
        self.overlay_banner_bottom()
            .map(|bottom| (bottom - 52.0) + 8.0)
            .unwrap_or(0.0)
    }

    /// 剪藏列表顶部让位高度：无浮层 54（搜索栏展开 94），有浮层取浮层底边 + 8。
    pub fn clips_top_h(&self) -> f32 {
        match self.overlay_banner_bottom() {
            Some(bottom) => bottom + 8.0,
            None => {
                if self.search_open {
                    94.0
                } else {
                    54.0
                }
            }
        }
    }

    pub fn has_active_filters(&self) -> bool {
        !self.search_text.trim().is_empty() || !self.conds.is_empty()
    }

    pub fn current_folder_id(&self) -> Option<FolderId> {
        // 单一文件夹芯片视作当前文件夹（导入默认归入）；多枚时不猜。
        if self.conds.folders.len() == 1 {
            return self.conds.folders.first().cloned();
        }
        match &self.nav {
            NavSel::Folder(id) => Some(id.clone()),
            _ => None,
        }
    }

    // ---------- 库与欢迎层 ----------

    pub fn open_welcome(&mut self, can_cancel: bool) {
        // 欢迎页/换库都要立刻释放内嵌快照子进程。
        self.snapshot_webview.destroy();
        if self.welcome.is_some() {
            if let Some(w) = &mut self.welcome {
                w.can_cancel = can_cancel;
                w.busy = false;
                w.error = None;
                // 关闭动画未收尾时重新打开：必须复位，否则透明度停在 0、卡片不可见。
                if w.closing {
                    w.closing = false;
                    w.anim = Spring::new(0.0);
                    w.anim.set(1.0);
                }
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
            if crate::ui::onboarding::onboarding_can_dismiss(w.can_cancel) {
                w.closing = true;
                w.anim.set(0.0);
            }
        }
    }

    // ---------- Quiet 双向同步 ----------

    /// 只更新条目上的 Quiet 关联（阅读器 / 单选详情 / 多选列表三处，避免整条覆盖）。
    fn apply_quiet_doc(&mut self, id: &ItemId, doc: Option<QuietDoc>) {
        if let Some(clip) = &mut self.clip_reader {
            if clip.item.as_ref().is_some_and(|item| &item.id == id) {
                if let Some(item) = clip.item.as_mut() {
                    item.quiet_doc = doc.clone();
                }
            }
        }
        if let Some((current, item, _)) = &mut self.sel_item {
            if current == id {
                item.quiet_doc = doc.clone();
            }
        }
        if let Some(slot) = self.sel_items.iter_mut().find(|item| &item.id == id) {
            slot.quiet_doc = doc;
        }
    }

    /// 高亮补丁落库后：把未推过、也不在待推队列里的批注立即推送。
    /// 先把待推条目写进当前内存状态并落盘任务，推送失败也不丢。
    fn maybe_queue_quiet_notes(&mut self, item: &Item, cx: &mut Context<Self>) {
        let Some(doc) = item.quiet_doc.as_ref() else {
            return;
        };
        let enqueue: Vec<QuietPendingComment> = item
            .highlights
            .iter()
            .filter(|hl| !hl.note.trim().is_empty() && !hl.quote.trim().is_empty())
            .filter(|hl| !doc.synced_note_ids.contains(&hl.id))
            .filter(|hl| {
                !doc.pending
                    .iter()
                    .any(|pending| pending.highlight_id == hl.id)
            })
            .map(|hl| QuietPendingComment {
                highlight_id: hl.id.clone(),
                quote: hl.quote.clone(),
                note: hl.note.clone(),
                created_at: hl.created_at,
            })
            .collect();
        if enqueue.is_empty() {
            return;
        }
        if let Some(clip) = &mut self.clip_reader {
            if let Some(current) = clip.item.as_mut().filter(|current| current.id == item.id) {
                if let Some(doc) = current.quiet_doc.as_mut() {
                    for comment in &enqueue {
                        if !doc
                            .pending
                            .iter()
                            .any(|pending| pending.highlight_id == comment.highlight_id)
                        {
                            doc.pending.push(comment.clone());
                        }
                    }
                }
            }
        }
        self.bg.send(Job::QuietPushNotes {
            id: item.id.clone(),
            enqueue,
        });
        cx.notify();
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
        // 换库：旧库的离线快照立刻释放，避免继续持有旧库路径的 WebView。
        self.snapshot_webview.destroy();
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
        self.quiet_versions = None;
        self.quiet_lost.clear();
        self.quiet_cli_missing = false;
        self.quiet_scan_versions = 0;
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
        self.search_debounce_at = None;
        self.search_text.clear();
        let search = self.search.clone();
        search.update(cx, |state, cx| state.set_value("", window, cx));
        self.conds.clear();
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
        // 后台检查已关联的 Quiet 文档（不阻塞 UI）；只有假后端不参与。
        if !self.fake_backend {
            self.bg.send(Job::QuietSyncScan);
        }
        // Quiet 图库：换库后重置扫描结果；仓库引用来自设置，无需重扫（进入仓库时才扫）。
        self.quiet_thumbs.clear();
        self.quiet_epoch += 1;
        self.quiet_layout_key = (0, 0, self.quiet_epoch, 0);
        self.quiet_gallery = ui::quiet_gallery_view::QuietGalleryPhase::Hidden;
        self.quiet_gallery_root = None;
        self.quiet_gallery_pending = false;
        self.quiet_loaded_repo = None;
        self.quiet_flat = Rc::new(Vec::new());
        self.quiet_owners.clear();
        self.quiet_repo_counts.clear();
        self.quiet_cancel_auto = false;
        self.cancel_quiet_scan();
        for repo in &mut self.quiet_repos {
            repo.available = ui::quiet_gallery_view::quiet_repo_available(&repo.path);
        }
        self.start_bridge(&info.root, &info.id);
        // 正文副表：旧库升级后后台分批回填（可中断续跑），完成前正文组为空。
        if !self.fake_backend {
            self.bg.send(Job::BodyBackfill);
        }
        // 开发版测试样例：空白开发库自动补种（后台线程，失败静默，完成可关闭通知）。
        #[cfg(fullfold_dev_edition)]
        {
            self.dev_samples_state = "";
            if !self.fake_backend && self.showcase_scene.is_none() {
                if crate::edition::current().is_dev() {
                    let ffmpeg =
                        fullfold_core::dev_samples::find_ffmpeg(&crate::video_extras::engines_dir());
                    self.dev_samples_state = "seeding";
                    self.bg.send(bg::Job::SeedDevSamples { ffmpeg });
                } else {
                    self.dev_samples_state = "release-identity";
                }
            } else {
                self.dev_samples_state = "disabled";
            }
        }
        if let Some(w) = &mut self.welcome {
            w.closing = true;
            w.anim.set(0.0);
        }
    }

    // ---------- 本地桥（浏览器扩展） ----------

    /// 网页演示没有本地桥（浏览器扩展捕获不参与演示）。
    #[cfg(target_family = "wasm")]
    fn start_bridge(&mut self, _root: &std::path::Path, _lib_id: &str) {}

    /// 打开库后启动桥；换库时旧句柄 drop 自动停，失败只记状态不崩。
    #[cfg(not(target_family = "wasm"))]
    fn start_bridge(&mut self, root: &std::path::Path, lib_id: &str) {
        self.bridge = None;
        self.bridge_error = None;
        if let Ok(mut st) = self.bridge_status.lock() {
            st.library = Some(lib_id.to_string());
        }
        let pair_code = fullfold_bridge::generate_pair_code();
        let (capture_tx, capture_rx) =
            std::sync::mpsc::channel::<fullfold_bridge::CaptureRequest>();
        let (job_tx, pending) = self.bg.forwarder();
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
                                color: f.color,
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
        // 扩展「存视频」的真实消费者：桥线程只入队（202 语义），秒存由后台完成。
        let (video_jobs, video_pending) = self.bg.forwarder();
        let video_sink: std::sync::Arc<dyn fullfold_bridge::VideoCaptureSink> =
            std::sync::Arc::new(crate::video_bridge::AppVideoSink::new(
                video_jobs,
                video_pending,
            ));
        let mut config = fullfold_bridge::BridgeConfig::new(pair_code, capture_tx, provider)
            .with_token_path(fullfold_bridge::token_path_for(root))
            .with_port_range(port_start, port_end)
            .with_edition(crate::edition::current().tag())
            .with_extension_version(
                crate::extension_version::bundled_version().map(str::to_string),
            )
            .with_video_sink(video_sink);
        // 插件版本按浏览器持久化在配置目录（正式版 `fullfold`，开发版 `fullfold-dev`），
        // 不写用户图库；下次启动的旧插件提醒据此判定。
        if let Some(path) = crate::extension_version::reports_path() {
            config = config.with_extension_reports_path(path);
        }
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
    /// 两个空间都同步各自偏好并持久化：图库与剪藏的展开/收起状态跨启动记住。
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
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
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
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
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
            #[cfg(fullfold_dev_edition)]
            Msg::DevSamples(result) => {
                match result {
                    Ok(outcome) => {
                        self.dev_samples_state = match outcome.status {
                            fullfold_core::dev_samples::DevSeedStatus::Seeded => "seeded",
                            fullfold_core::dev_samples::DevSeedStatus::UpToDate => "up-to-date",
                            fullfold_core::dev_samples::DevSeedStatus::SkippedNonEmpty => "skipped",
                        };
                        if outcome.status == fullfold_core::dev_samples::DevSeedStatus::Seeded {
                            let mut body = format!(
                                "已为开发库生成 {} 条样例（统一标签 dev-samples）。",
                                outcome.seeded
                            );
                            if outcome.video == fullfold_core::dev_samples::DevVideoStatus::SkippedNoFfmpeg {
                                body.push_str("视频样例因本机未安装 ffmpeg 已跳过。");
                            }
                            if let Some(skipped) = outcome.skipped.first() {
                                body.push_str(skipped);
                                body.push('。');
                            }
                            body.push_str("用 fullfold-cli dev-samples --reset 可随时重置。");
                            self.notify_important(
                                "dev-samples",
                                "开发版测试样例已就绪",
                                body,
                                false,
                                None,
                            );
                            self.refresh_stats();
                            self.request_query(false);
                        }
                    }
                    Err(error) => {
                        self.dev_samples_state = "failed";
                        eprintln!("DEV-SAMPLES seed failed: {error}");
                    }
                }
                // 样例状态变化要立刻落到 devtools 状态文件（E2E 等待 seed 完成）。
                #[cfg(feature = "devtools")]
                crate::devtools::touch_state(self, cx);
                cx.notify();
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
                                .map(|i| i.kind == ItemKind::Image)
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
                            // 找不到可预览项时立即关闭，避免 overlay 悬空吞按键。
                            if let Some((old_index, old_id, mode)) = prev_preview {
                                let new_ids: Vec<ItemId> =
                                    self.items.iter().map(|item| item.id.clone()).collect();
                                let new_previewable: Vec<bool> = self
                                    .items
                                    .iter()
                                    .map(|i| i.kind == ItemKind::Image)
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
                            // Ctrl+K 面板确认打开的条目：面板词已在就地结果里落地，这里按 id 打开。
                            if let Some(id) = self.pending_panel_open.take() {
                                if let Some(ix) = self.items.iter().position(|i| i.id == id) {
                                    self.selection = vec![id];
                                    self.anchor_ix = Some(ix);
                                    self.load_selection();
                                    self.open_any(ix, window, cx);
                                    cx.notify();
                                } else {
                                    self.pending_panel_find = None;
                                    self.show_notice("该条目被当前筛选排除".into());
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
                            #[cfg(target_family = "wasm")]
                            crate::web_scene::apply_once(self, window, cx);
                            // 列表首次就绪即初始化 devtools（空库也要写状态）；spec 只应用一次。
                            #[cfg(feature = "devtools")]
                            {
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
                            color: fld.color.clone(),
                        })
                        .collect();
                }
                self.folders = f;
            }
            Msg::Counts(Err(e)) | Msg::Tags(Err(e)) | Msg::Folders(Err(e)) => {
                self.show_notice(e);
            }
            Msg::Item { id, item, exif } => {
                // 阅读器常开时不受选中门控：导出自动关联后立即回填 Quiet 指针。
                if let (Some(clip), Ok(it)) = (&mut self.clip_reader, &item) {
                    if clip.item.as_ref().is_some_and(|current| current.id == it.id) {
                        if let Some(current) = clip.item.as_mut() {
                            current.quiet_doc = it.quiet_doc.clone();
                        }
                    }
                }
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
                video,
            } => {
                self.apply_article_full(id, item, dir, markdown, snapshot, video, cx);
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
            Msg::QuietLibraries(res) => {
                // 仓库选择器与导出弹窗共用同一个列库任务：按当前打开的弹窗路由。
                if self.quiet_dialog.is_some() {
                    self.handle_quiet_libraries(res);
                } else {
                    self.handle_quiet_repo_picker_libraries(res);
                    cx.notify();
                }
            }
            Msg::QuietGalleryScanned { repo_id, result } => {
                self.apply_quiet_gallery_scan(repo_id, result, window, cx);
            }
            Msg::QuietGalleryProgress { repo_id, progress } => {
                if self.quiet_gallery_pending
                    && self.quiet_loaded_repo.as_deref() == Some(repo_id.as_str())
                    && self.quiet_gallery_active()
                {
                    self.quiet_scan_progress = Some(progress);
                    cx.notify();
                }
            }
            Msg::QuietGalleryCanceled { repo_id } => {
                if self.quiet_loaded_repo.as_deref() == Some(repo_id.as_str()) {
                    let auto = std::mem::take(&mut self.quiet_cancel_auto);
                    self.quiet_gallery_pending = false;
                    self.quiet_scan_progress = None;
                    self.quiet_scan_cancel = None;
                    // 取消不落错误态：已有结果保留；从未成功过就回到隐藏态。
                    if !matches!(
                        self.quiet_gallery,
                        ui::quiet_gallery_view::QuietGalleryPhase::Ready(_)
                    ) {
                        self.quiet_gallery = ui::quiet_gallery_view::QuietGalleryPhase::Hidden;
                        // 离开视图触发的取消：用户很可能马上回来，回到视图后自动重扫，
                        // 不停在「没有可用的 Quiet 仓库」等手动刷新。
                        if auto && self.quiet_gallery_active() {
                            if let crate::NavSel::QuietRepo(id) = &self.nav {
                                let id = id.clone();
                                self.request_quiet_repo_scan(&id);
                            }
                        }
                    }
                    cx.notify();
                }
            }
            Msg::QuietThumb { source, px, path } => {
                self.apply_quiet_thumb(source, px, path, cx);
            }
            Msg::QuietFolders { library, result } => self.handle_quiet_folders(library, result),
            Msg::QuietFolderCreated { library, result } => {
                self.handle_quiet_folder_created(library, result, window, cx);
            }
            Msg::QuietCliDone(res) => {
                let ok = res.is_ok();
                self.handle_quiet_cli_done(res);
                // 导出成功后刷新当前阅读器条目的关联状态，Share 菜单立即显示「已在 Quiet 中」。
                if ok {
                    if let Some(id) = self.clip_reader.as_ref().map(|clip| clip.id.clone()) {
                        self.bg.send(Job::Item {
                            id,
                            want_exif: false,
                        });
                    }
                }
            }
            Msg::QuietSyncItem {
                id,
                lost,
                version,
                pushed: _,
                pending: _,
                item,
            } => {
                if lost {
                    self.quiet_lost.insert(id.clone());
                } else {
                    self.quiet_lost.remove(&id);
                }
                if let Some(item) = item {
                    self.apply_quiet_doc(&id, item.quiet_doc.clone());
                }
                if let Some(version) = version {
                    if self.quiet_versions.as_ref().is_some_and(|dlg| dlg.id == id) {
                        self.bg.send(Job::QuietVersions(id.clone()));
                    }
                    self.quiet_scan_versions += 1;
                    let _ = version;
                }
            }
            Msg::QuietScanDone { error } => {
                self.quiet_cli_missing =
                    error.as_deref().is_some_and(|e| e.contains("未检测到 quiet"));
                if self.quiet_scan_versions > 0 {
                    self.show_notice(format!(
                        "已从 Quiet 同步 {} 个新版本",
                        self.quiet_scan_versions
                    ));
                }
                self.quiet_scan_versions = 0;
            }
            Msg::QuietNotesPushed {
                id,
                pushed,
                item,
                ..
            } => {
                if let Some(item) = item {
                    self.apply_quiet_doc(&id, item.quiet_doc.clone());
                }
                if pushed > 0 {
                    self.show_notice(format!("已推送 {pushed} 条批注到 Quiet"));
                }
            }
            Msg::QuietUnlinked { id, result } => match result {
                Ok(_item) => {
                    self.apply_quiet_doc(&id, None);
                    self.quiet_lost.remove(&id);
                    self.show_notice("已解除 Quiet 关联（Quiet 文档与已存版本保留）".into());
                }
                Err(e) => self.notify_important("quiet-unlink", "解除关联失败", e, true, None),
            },
            Msg::QuietVersions { id, result } => self.handle_quiet_versions(id, result),
            Msg::QuietVersionContent { id, file, result } => {
                self.handle_quiet_version_content(id, file, result);
            }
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
            Msg::VideoIntakeDone { result } => match result {
                Ok(notice) => {
                    let suffix = notice
                        .expected_bytes
                        .map(|bytes| format!("，预计 {}", video_intake::bytes_label(bytes)))
                        .unwrap_or_default();
                    let text = if notice.duplicate {
                        format!("视频剪藏已在库中：{}{suffix}", notice.title)
                    } else {
                        format!("已秒存视频剪藏：{}{suffix}（不会自动下载）", notice.title)
                    };
                    self.show_notice(text);
                    self.refresh_stats();
                    self.request_query(false);
                }
                Err(message) => self.show_notice(format!("视频秒存失败：{message}")),
            },
            Msg::VideoDownloadProgress {
                id,
                phase,
                downloaded,
                total,
            } => {
                if let Some(dl) = self.video_dl.get_mut(&id) {
                    dl.phase = phase;
                    dl.downloaded = downloaded;
                    // 引擎没回报总量时沿用此前的估计，避免进度条从头再来。
                    dl.total = total.or(dl.total);
                    cx.notify();
                }
            }
            Msg::VideoDownloadDone { id, result } => {
                self.video_dl.remove(&id);
                match result {
                    Ok(summary) => {
                        self.video_dl_fail.remove(&id);
                        if let Some(slot) = Rc::make_mut(&mut self.items)
                            .iter_mut()
                            .find(|item| item.id == id)
                        {
                            slot.video_ready = true;
                            slot.bytes = summary.bytes;
                            if summary.duration_ms > 0 {
                                slot.duration_ms = summary.duration_ms;
                            }
                            if summary.width > 0 {
                                slot.width = summary.width;
                            }
                            if summary.height > 0 {
                                slot.height = summary.height;
                            }
                        }
                        // 正在阅读该条目：把播放状态直接补进阅读器，无需重新加载整篇。
                        if let Some(clip) = self.clip_reader.as_mut()
                            && clip.id == id
                        {
                            clip.video = Some(bg::ReaderVideoState {
                                ready: true,
                                file: Some(summary.path.clone()),
                            });
                            if let Some(item) = clip.item.as_mut() {
                                item.bytes = summary.bytes;
                                if summary.duration_ms > 0 {
                                    item.duration_ms = summary.duration_ms;
                                }
                                if summary.width > 0 {
                                    item.width = summary.width;
                                }
                                if summary.height > 0 {
                                    item.height = summary.height;
                                }
                            }
                        }
                        self.show_notice(if summary.already_ready {
                            "视频已可离线播放".to_string()
                        } else {
                            format!("视频下载完成：{}", video_intake::bytes_label(summary.bytes))
                        });
                        self.refresh_stats();
                        self.request_query(false);
                        cx.notify();
                    }
                    Err(message) => {
                        // 取消是用户主动行为：清干净状态，不落「失败」。
                        if message.contains("已取消") {
                            self.show_notice("已取消视频下载".into());
                        } else {
                            self.video_dl_fail.insert(id.clone(), message.clone());
                            self.show_notice(format!("视频下载失败：{message}"));
                        }
                        cx.notify();
                    }
                }
            }
            Msg::VideoEnginesReport { result } => {
                self.video_engines = Some(result);
                cx.notify();
            }
            Msg::VideoEngineProgress {
                tool,
                stage,
                downloaded,
                total,
            } => {
                match &mut self.video_engine_install {
                    Some(ui) if ui.tool == tool => {
                        ui.stage = stage;
                        ui.downloaded = downloaded;
                        ui.total = total;
                    }
                    _ => {
                        self.video_engine_install = Some(VideoEngineInstallUi {
                            tool,
                            stage,
                            downloaded,
                            total,
                        });
                    }
                }
                cx.notify();
            }
            Msg::VideoEngineInstalled { tool, result } => {
                if self.video_engine_install.as_ref().is_some_and(|ui| ui.tool == tool) {
                    self.video_engine_install = None;
                }
                match result {
                    Ok(path) => self.show_notice(format!(
                        "{} 已安装：{}",
                        tool.label(),
                        path.display()
                    )),
                    Err(message) => self.show_notice(format!(
                        "{} 安装失败：{message}",
                        tool.label()
                    )),
                }
                // 安装结束立即复检一次，行状态与按钮随之更新。
                self.bg.send(Job::VideoEnginesStatus);
                cx.notify();
            }
            Msg::Items(items) => {
                self.sel_items = items;
            }
            Msg::Patched { id, result } => match result {
                Ok(item) => {
                    // 同步更新单选详情、多选列表与画廊卡片（确保标题立即同步）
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
                            // 用户已点 × 关闭过提示的条目不再补记。
                            if !next.failed_images_dismissed {
                                if let Some(md) = clip.markdown.as_deref() {
                                    ui::reader_pane::record_remote_images(&mut next.failed_images, md);
                                }
                            }
                            clip.item = Some(next);
                        }
                    }
                    if sync_hl {
                        self.sync_clip_highlights(cx);
                    }
                    // 新增的批注实时推到 Quiet（异步，不阻塞 UI；失败进待推队列）。
                    self.maybe_queue_quiet_notes(&item, cx);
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
                                if self.nav == NavSel::Folder(del_id.clone()) {
                                    self.nav = NavSel::All;
                                    self.reset_scroll_pending = true;
                                }
                                // 文件夹芯片随文件夹删除一并移除，避免指向已不存在的条件。
                                self.conds.folders.retain(|f| f != &del_id);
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
                    // 改色失败：本地乐观值还没落盘，重拉盘上状态让侧栏回滚。
                    if let Some(job) = folder_resync_job_after_failure(what, self.space.scope()) {
                        self.bg.send(job);
                    }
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
                    // 原图路径回填后立刻重绘，让预览从「正在加载原图」切到 Ready。
                    cx.notify();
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
                        "ico" => ImageFormat::Ico,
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
                // 扫描会重建索引并清空正文副表：同会话内立即补一次后台回填。
                if !self.fake_backend {
                    self.bg.send(Job::BodyBackfill);
                }
            }
            Msg::BodyBackfillDone { indexed, ms } => {
                crate::logging::line(
                    "info",
                    &format!("body-backfill done indexed={indexed} elapsed={ms}ms"),
                );
            }
        }
        #[cfg(feature = "devtools")]
        devtools::touch_state(self, cx);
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
    /// 启动提示：上次会话记录的任一浏览器插件版本落后于内置最新版时，弹一枚可关闭的
    /// 轻提示（点击进「设置 → 浏览器扩展」）。同一批（浏览器, 版本）只提示一次；
    /// 插件升级或桌面端内置版本变化后才会再次提示。
    fn maybe_show_extension_update_hint(&mut self) {
        // 演示 / 性能基准 / 假后端保持安静，与「新版本亮点」的既有逻辑一致。
        if self.is_fake || self.perf_on || self.showcase_scene.is_some() {
            return;
        }
        let Some(bundled) = extension_version::bundled_version() else {
            return;
        };
        let Some(signature) = extension_version::startup_prompt(
            &self.extension_reports,
            Some(bundled),
            self.settings.extension_prompted.as_deref(),
        ) else {
            return;
        };
        let outdated =
            extension_version::outdated_browsers(&self.extension_reports, Some(bundled));
        let summary = extension_version::outdated_summary(&outdated);
        // 先记签名再展示：即使这一帧没渲染出来，也不会在下次启动重复打扰。
        self.settings.extension_prompted = Some(signature);
        settings::save(&self.settings);
        self.notify_important(
            "extension-update",
            "浏览器插件有新版本",
            format!("{summary} 低于内置 v{bundled}，点击「插件设置」查看升级步骤。"),
            false,
            Some(ui::notifications::NoticeAction::OpenExtension),
        );
    }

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
        // 新卡片出现也是一次可观测状态：devtools 状态文件要立刻带上它，
        // 真实点击 E2E 才能在卡片出现后马上拿到关闭/动作探针。
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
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
                    | NavSel::Highlighted
                    | NavSel::Uncategorized
                    | NavSel::Untagged
                    | NavSel::Tag(_)
                    | NavSel::Folder(_)
            )
            || !self.conds.is_empty()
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

    /// 剪贴板只有文本且含「视频类」链接时，按「粘贴视频链接」秒存进剪藏栏；
    /// 普通网页链接返回 false，保持改动前的图片导入 / 无图提示行为。
    pub fn paste_video_link(&mut self, cx: &mut Context<Self>) -> bool {
        if self.lib.is_none() {
            return false;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let mut text = String::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::String(value) => {
                    text.push_str(value.text());
                    text.push('\n');
                }
                ClipboardEntry::Image(_) | ClipboardEntry::ExternalPaths(_) => return false,
                _ => {}
            }
        }
        let Some(url) = video_intake::video_url_from_text(&text) else {
            return false;
        };
        self.start_video_intake(url, cx);
        true
    }

    /// 粘贴链接秒存：后台探测元数据（需要已安装 yt-dlp），完成后落入剪藏栏。
    pub fn start_video_intake(&mut self, url: String, cx: &mut Context<Self>) {
        if self.lib.is_none() {
            self.show_notice("先打开一个图库".into());
            cx.notify();
            return;
        }
        self.show_notice("已识别视频链接，正在解析元数据…".into());
        self.bg.send(Job::VideoProbeAndSave { url });
        cx.notify();
    }

    /// 手动下载单条视频剪藏：引擎缺失先去设置引导；已下载/下载中不重复触发。
    pub fn start_video_download(&mut self, id: ItemId, cx: &mut Context<Self>) {
        if self.video_dl.contains_key(&id) {
            return;
        }
        if crate::video_extras::installed_toolset().is_err() {
            self.show_notice("视频下载引擎未安装：先在设置 → 连接 页安装 yt-dlp 与 ffmpeg".into());
            self.open_settings(ui::settings_modal::SettingsTab::Connections, cx);
            self.request_video_engines_status();
            cx.notify();
            return;
        }
        // 平台与预计体量：卡片摘要优先，回退到已打开的详情条目。
        let mut platform = None;
        let mut expected: Option<u64> = None;
        if let Some(item) = self.items.iter().find(|item| item.id == id) {
            platform = item.platform.clone();
            expected = item.expected_bytes;
        }
        if let Some(item) = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.item.as_ref())
            .filter(|item| item.id == id)
        {
            if platform.is_none() {
                platform = item
                    .source_url
                    .as_deref()
                    .and_then(fullfold_core::video::detect_platform);
            }
            if expected.is_none() {
                expected = item.expected_bytes;
            }
        }
        // 磁盘空间预检：宁可先提示，也不让用户在下载失败后才发现空间不够。
        if let Some(lib) = &self.lib
            && let Some(free) = crate::video_extras::free_bytes(&lib.root)
        {
            const MARGIN: u64 = 256 * 1024 * 1024;
            let needed = expected.map(|bytes| bytes.saturating_add(MARGIN));
            let required_text = match needed {
                Some(bytes) => format!("预计需要 {} 以上", video_intake::bytes_label(bytes)),
                None => format!(
                    "视频大小未知，至少需预留 {}",
                    video_intake::bytes_label(MARGIN * 2)
                ),
            };
            if free < needed.unwrap_or(MARGIN * 2) {
                self.show_notice(format!(
                    "磁盘空间不足：当前可用 {}，{}。清理磁盘后重试。",
                    video_intake::bytes_label(free),
                    required_text
                ));
                cx.notify();
                return;
            }
        }
        // 小红书下载需要登录态：一次性会话在这里消费，绝不落盘。
        let cookie = match platform.as_deref() {
            Some("xiaohongshu") => self
                .bridge
                .as_ref()
                .and_then(|bridge| bridge.take_video_session())
                .map(|session| session.cookie_header),
            _ => None,
        };
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.video_dl_fail.remove(&id);
        self.video_dl.insert(
            id.clone(),
            VideoDlUi {
                cancel: cancel.clone(),
                downloaded: 0,
                total: expected,
                phase: "download",
                cancelling: false,
            },
        );
        self.show_notice("开始下载视频…".into());
        self.bg.send(Job::VideoDownload { id, cancel, cookie });
        cx.notify();
    }

    /// 取消正在进行的视频下载：置旗标后等后台回包确认，界面显示「取消中」。
    pub fn cancel_video_download(&mut self, id: &ItemId, cx: &mut Context<Self>) {
        if let Some(dl) = self.video_dl.get_mut(id) {
            dl.cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
            dl.cancelling = true;
            cx.notify();
        }
    }

    /// 进入设置「视频下载引擎」区或安装结束后复检一次（无轮询）。
    pub(crate) fn request_video_engines_status(&mut self) {
        self.video_engines = None;
        self.bg.send(Job::VideoEnginesStatus);
    }

    /// 显式同意体积后安装一个引擎；同时只允许一个安装任务。
    pub(crate) fn start_video_engine_install(
        &mut self,
        tool: fullfold_core::video::EngineTool,
        cx: &mut Context<Self>,
    ) {
        if self.video_engine_install.is_some() {
            return;
        }
        self.video_engine_install = Some(VideoEngineInstallUi {
            tool,
            stage: "download",
            downloaded: 0,
            total: None,
        });
        self.bg.send(Job::VideoEnginesInstall { tool });
        cx.notify();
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
            // 「全部 / 未读 / 文件夹 / 标签」等视图都排除已归档条目。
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
            let Some(dest_dir) = crate::pick::folder("选择导出目标文件夹").await else {
                #[cfg(target_family = "wasm")]
                let _ = this.update(cx, |this, cx| {
                    this.show_notice("网页演示版不支持导出原图".to_string());
                    cx.notify();
                });
                #[cfg(not(target_family = "wasm"))]
                let _ = &this;
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.bg.send(Job::Export { ids, dest_dir });
                cx.notify();
            });
        })
        .detach();
    }

    /// Quiet 仓库列表 → 设置持久化（名称 + 路径；只存引用，不存扫描结果）。
    pub(crate) fn persist_quiet_repos(&mut self) {
        self.settings.quiet_repos = self
            .quiet_repos
            .iter()
            .map(|repo| settings::QuietRepoSettings {
                name: repo.name.clone(),
                path: repo.path.clone(),
            })
            .collect();
        self.save_preferences();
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
            colors: self.conds.colors.clone(),
            exts: self.conds.exts.clone(),
            tags: self.conds.tags.clone(),
            folders: self.conds.folders.clone(),
            // 类型芯片：只选一种才生效；两种都选等于不限（当前空间类型一一对应时无入口）。
            kind: if self.conds.kinds.len() == 1 {
                self.conds.kinds.first().copied()
            } else {
                None
            },
            scope: Some(self.space.scope()),
            ..Default::default()
        };
        // 整理状态是普通条件，不再依赖「全部」导航；芯片可见即可清除。
        filter.uncategorized = self.conds.uncategorized;
        filter.untagged = self.conds.untagged;
        match &self.nav {
            NavSel::All => {}
            NavSel::Unread => filter.unread = true,
            NavSel::Inbox => filter.inbox = true,
            NavSel::Archived => filter.archived = true,
            NavSel::Highlighted => filter.has_highlights = true,
            // 旧导航残留（信息栏跳转等）：作为附加条件并入同一张 Filter。
            NavSel::Uncategorized => filter.uncategorized = true,
            NavSel::Untagged => filter.untagged = true,
            NavSel::Tag(t) => {
                if !filter.tags.contains(t) {
                    filter.tags.push(t.clone());
                }
            }
            NavSel::Folder(f) => {
                if !filter.folders.contains(f) {
                    filter.folders.push(f.clone());
                }
            }
            NavSel::Trash => filter.trashed = true,
            // Quiet 仓库是独立只读视图（不来自图库条目），查询按「全部」兜底。
            NavSel::QuietRepo(_) => {}
        }
        filter
    }

    pub fn request_query(&mut self, clear_selection: bool) {
        self.query_gen += 1;
        self.query_clear_on_apply = clear_selection;
        self.deferred_query = None;
        self.load_error = None;
        // 显式查询以当前文本为准：取消防抖并记录已应用词，避免重复一发。
        self.search_debounce_at = None;
        self.last_query_text = self.search_text.clone();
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
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        self.exif_open = false;
        // 快看内切图先保留旧内容到新数据回包再替换（信息栏被浮层遮挡，没有误操作
        // 旧内容的机会）；图库点击/多选/切库等其余路径照旧先清空，显示「加载中…」。
        if !selection_keeps_stale_content(self.overlay.as_ref().map(|ov| ov.mode)) {
            self.sel_item = None;
        }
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
            self.load_selection();
        } else {
            let already = selection_already_loaded(
                &self.selection,
                self.sel_item.as_ref().map(|(id, _, _)| id.as_str()),
                &self.items[ix].id,
            );
            self.selection = vec![self.items[ix].id.clone()];
            self.anchor_ix = Some(ix);
            // 同一项重复选中（快看开关/切图）不重载检查器数据，避免预览区熄灭再重建。
            if !already {
                self.load_selection();
            }
        }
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
                    let top_safe = TOP_SAFE_H + self.top_banner_extra();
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

    pub(crate) fn navigate_arrow(&mut self, dir: &str, shift: bool, cx: &mut Context<Self>) {
        // Quiet 图库是只读浏览视图：方向键不参与图库选中与列表导航。
        if self.quiet_gallery_active() {
            return;
        }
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
        };
        if let Some(it) = self.items.get(idx) {
            st.item_id = Some(it.id.clone());
        }
        st.anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, Instant::now());
        self.overlay = Some(st);
        if let Some(it) = self.items.get(idx) {
            let id = it.id.clone();
            // 动图原图会把全部帧解码进内存（数百 MB 起），灯箱只用静态 1024 缩略图。
            if !is_animated_ext(&it.ext) {
                let _ = self.original_for_preview(&id);
            }
        }
    }

    /// 快照正文图片灯箱入口：`src` 来自内嵌 WebView 的图片点击 IPC。
    ///
    /// 只接受当前文章 `files/` 内的静态图片（动图/越权/data:/外链一律忽略）；
    /// 渲染、缩放与遮挡语义见 `render_image_preview` 与 `OcclusionInput`。
    fn open_image_preview(&mut self, src: &str) -> bool {
        let Some(clip) = &self.clip_reader else {
            return false;
        };
        if clip.view_mode != ui::reader_pane::ReaderViewMode::Snapshot {
            return false;
        }
        let Some(item) = clip.item.as_ref() else {
            return false;
        };
        let Some(dir) = clip.dir.as_ref() else {
            return false;
        };
        let files_root = dir.join("files");
        if !files_root.is_dir() {
            return false;
        }
        let mount = crate::snapshot_webview::MountedSnapshot {
            item_id: item.id.clone(),
            files_root,
            video: None,
        };
        let Some(path) = crate::snapshot_webview::preview_path_for(&mount, src) else {
            return false;
        };
        let mut st = ImagePreview {
            anchor: ImagePreviewAnchor::Reader {
                item_id: item.id.clone(),
                mode: ui::reader_pane::ReaderViewMode::Snapshot,
            },
            img_size: preview_pixel_size(&path),
            path,
            zoom: 1.0,
            pan: point(px(0.), px(0.)),
            drag: None,
            dragged: false,
            actual: false,
            anim: Tween::new(0.0),
            closing: false,
            quiet_index: None,
            info_open: false,
        };
        st.anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, Instant::now());
        self.image_preview = Some(st);
        // WebView 隐藏后键盘焦点必须回到 GPUI，否则 Esc 关不掉灯箱。
        self.snapshot_preview_focus_pending = true;
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        true
    }

    /// 纯净阅读正文图片灯箱入口：与快照共用同一套单图预览（缩放/拖动/Esc），
    /// 只接受当前文章的本地静态图片路径（动图与远程图在插件层已拦截）。
    pub(crate) fn open_clean_image_preview(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(clip) = &self.clip_reader else {
            return;
        };
        if clip.view_mode != ui::reader_pane::ReaderViewMode::Clean {
            return;
        }
        let Some(item) = clip.item.as_ref() else {
            return;
        };
        let mut st = ImagePreview {
            anchor: ImagePreviewAnchor::Reader {
                item_id: item.id.clone(),
                mode: ui::reader_pane::ReaderViewMode::Clean,
            },
            img_size: preview_pixel_size(&path),
            path,
            zoom: 1.0,
            pan: point(px(0.), px(0.)),
            drag: None,
            dragged: false,
            actual: false,
            anim: Tween::new(0.0),
            closing: false,
            quiet_index: None,
            info_open: false,
        };
        st.anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, Instant::now());
        self.image_preview = Some(st);
        self.snapshot_preview_focus_pending = true;
        cx.notify();
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 关闭图片灯箱：淡出后由 `tick_animations` 收尾，WebView 随遮挡解除自动复显。
    pub(crate) fn close_image_preview(&mut self) {
        if let Some(st) = &mut self.image_preview {
            st.closing = true;
            st.anim
                .retarget(0.0, OVERLAY_OUT_MS, Curve::EaseIn, Instant::now());
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// Quiet 图库图片灯箱：只读浏览，支持上一张/下一张与只读信息栏；动图走静态首帧。
    pub fn open_quiet_image_preview(&mut self, image: &fullfold_core::quiet_gallery::QuietImage) {
        if self.space != AppSpace::Gallery || !matches!(self.nav, NavSel::QuietRepo(_)) {
            return;
        }
        let index = self.quiet_flat.iter().position(|i| i.rel == image.rel);
        let Some((path, img_size)) = self.quiet_preview_media(image) else {
            return;
        };
        let mut st = ImagePreview {
            anchor: ImagePreviewAnchor::QuietGallery,
            img_size,
            path,
            zoom: 1.0,
            pan: point(px(0.), px(0.)),
            drag: None,
            dragged: false,
            actual: false,
            anim: Tween::new(0.0),
            closing: false,
            quiet_index: index,
            info_open: true,
        };
        st.anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, Instant::now());
        self.image_preview = Some(st);
        self.snapshot_preview_focus_pending = true;
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// Quiet 图片的灯箱媒体路径与像素尺寸。
    ///
    /// 动图与 GPUI 不一定能解码的格式（tiff/ico/avif…）都走静态首帧缩略图；
    /// svg 由 GPUI 直接栅格化，png/jpg/bmp 直接用原图。缩略图就绪前返回 None 并排队。
    fn quiet_preview_media(
        &mut self,
        image: &fullfold_core::quiet_gallery::QuietImage,
    ) -> Option<(PathBuf, Option<(f32, f32)>)> {
        let original = image.abs_path(self.quiet_gallery_root.as_deref().unwrap_or_else(|| {
            std::path::Path::new(".")
        }));
        let ext = image.ext();
        let needs_thumb =
            is_animated_ext(&ext) || !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "svg" | "bmp");
        if needs_thumb {
            if let Some(big) = self.quiet_thumbs.get(&(original.clone(), 1024u32)) {
                let size = preview_pixel_size(&big);
                Some((big, size))
            } else if let Some(small) = self.quiet_thumbs.get(&(original.clone(), 512u32)) {
                let size = preview_pixel_size(&small);
                Some((small, size))
            } else {
                self.quiet_thumbs
                    .request_pinned(&(original.clone(), 512u32), &self.bg);
                self.show_notice("正在准备图片预览…".into());
                None
            }
        } else {
            let size = preview_pixel_size(&original);
            Some((original, size))
        }
    }

    /// Quiet 灯箱上一张/下一张：在平铺序列内循环，只换图片内容，保留灯箱与缩放归位。
    pub fn quiet_preview_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(st) = &self.image_preview else {
            return;
        };
        if !matches!(st.anchor, ImagePreviewAnchor::QuietGallery) {
            return;
        }
        let Some(ix) = st.quiet_index else {
            return;
        };
        let n = self.quiet_flat.len();
        if n == 0 {
            return;
        }
        let step = if delta >= 0 { 1isize } else { -1isize };
        let next = ((ix as isize + step).rem_euclid(n as isize)) as usize;
        let image = self.quiet_flat[next].clone();
        let Some((path, img_size)) = self.quiet_preview_media(&image) else {
            return;
        };
        if let Some(st) = &mut self.image_preview {
            st.quiet_index = Some(next);
            st.path = path;
            st.img_size = img_size;
            st.zoom = 1.0;
            st.actual = false;
            st.pan = point(px(0.), px(0.));
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 快照灯箱的小图标按钮：与快看顶栏同款 28px 悬停底。
    fn snapshot_preview_icon_button(
        &self,
        key: &'static str,
        icon: IconName,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let mut btn = div()
            .id(key)
            .w(px(28.))
            .h(px(28.))
            .rounded(px(7.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(alpha_mul(p.hover, self.hover_value(key)))
            .child(icon_el(icon, 14., p.text_secondary));
        #[cfg(feature = "devtools")]
        {
            let probe = match key {
                "sp:prev" => Some(self.devtools_hub.rects.quiet_prev.clone()),
                "sp:next" => Some(self.devtools_hub.rects.quiet_next.clone()),
                "sp:info" => Some(self.devtools_hub.rects.quiet_info.clone()),
                _ => None,
            };
            if let Some(slot) = probe {
                btn = btn.child(crate::devtools::rect_probe(slot));
            }
        }
        btn = btn.on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_hover_target(key, if *h { 1. } else { 0. });
            cx.notify();
        }));
        btn
    }

    /// Quiet 灯箱只读信息栏：名称 / 路径 / 尺寸 / 大小 / 所属文档（点击定位到文件管理器）。
    fn render_quiet_preview_info(
        &self,
        ix: usize,
        image: Option<&fullfold_core::quiet_gallery::QuietImage>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let _ = ix;
        let (rel, bytes, name) = image
            .map(|i| (i.rel.clone(), i.size, i.name.clone()))
            .unwrap_or_default();
        let abs = self
            .quiet_gallery_root
            .as_ref()
            .map(|root| {
                let mut path = root.clone();
                for part in rel.split('/') {
                    if !part.is_empty() {
                        path.push(part);
                    }
                }
                path
            })
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let dims = self
            .image_preview
            .as_ref()
            .and_then(|st| st.img_size)
            .map(|(w, h)| format!("{w:.0} × {h:.0} px"))
            .unwrap_or_else(|| "—".to_string());
        let owner = self.quiet_owners.get(&rel).cloned();
        let owner_title = owner.as_ref().map(|doc| {
            std::path::Path::new(doc)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| doc.clone())
        });
        let owner_hover = self.hover_value("sp:owner");
        let row = |label: &str, value: AnyElement| {
            v_flex()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(crate::ui::metrics::TEXT_BADGE))
                        .text_color(p.text_tertiary)
                        .child(label.to_string()),
                )
                .child(value)
        };
        let value_style = |text: String| {
            div()
                .min_w(px(0.))
                .text_size(px(crate::ui::metrics::TEXT_CAPTION))
                .line_height(relative(crate::ui::metrics::LH_BODY))
                .text_color(p.text_secondary)
                .child(text)
        };
        let mut panel = v_flex()
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(px(232.))
            .flex_shrink_0()
            .px(px(14.))
            .py(px(12.))
            .gap(px(12.))
            .bg(p.raised)
            .border_l_1()
            .border_color(p.divider)
            .occlude()
            .child(
                div()
                    .text_size(px(crate::ui::metrics::TEXT_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child("图片信息"),
            )
            .child(row("名称", value_style(name).into_any_element()))
            .child(row("路径", value_style(abs).into_any_element()))
            .child(row("尺寸", value_style(dims).into_any_element()))
            .child(row("大小", value_style(crate::fake::fmt_size(bytes)).into_any_element()));
        let owner_value = match (&owner_title, &owner) {
            (Some(title), Some(doc)) => {
                let doc = doc.clone();
                let jump = div()
                    .id("sp:owner")
                    .min_w(px(0.))
                    .rounded(px(5.))
                    .px(px(4.))
                    .mx(px(-4.))
                    .cursor_pointer()
                    .bg(crate::palette::alpha_mul(p.hover, owner_hover))
                    .text_size(px(crate::ui::metrics::TEXT_CAPTION))
                    .text_color(p.accent)
                    .child(title.clone())
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("sp:owner", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if let Some(root) = this.quiet_gallery_root.clone() {
                            let mut path = root;
                            for part in doc.split('/') {
                                if !part.is_empty() {
                                    path.push(part);
                                }
                            }
                            this.bg.send(crate::bg::Job::RevealPath { path });
                        }
                    }));
                jump.into_any_element()
            }
            _ => value_style("未归类（没有文档引用）".to_string()).into_any_element(),
        };
        panel = panel.child(row("所属文档", owner_value));
        panel
    }

    /// 快照正文图片灯箱：与图库快看同款的遮罩 + 卡片 + 缩放/拖动/双击交互（单图、无切图）。
    fn render_image_preview(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let now = Instant::now();
        let (path, zoom, pan, actual, prog, img_size, quiet_meta, info_open) = {
            let st = self.image_preview.as_ref()?;
            let quiet_meta = match st.anchor {
                ImagePreviewAnchor::QuietGallery => {
                    st.quiet_index.map(|ix| (ix, self.quiet_flat.get(ix).cloned()))
                }
                _ => None,
            };
            (
                st.path.clone(),
                st.zoom,
                st.pan,
                st.actual,
                st.anim.value(now).clamp(0.0, 1.0),
                st.img_size,
                quiet_meta,
                st.info_open,
            )
        };
        let p = self.palette;
        let frame = crate::motion::overlay_frame(prog);
        let (_, _, card_w, card_h) =
            crate::ui::overlay::quicklook_card_rect(self.viewport_w, self.viewport_h);
        let header_h = 44.0;
        let body_h = (card_h - header_h).max(120.0);
        let max_w = (card_w - 24.0).max(120.0);
        let max_h = (body_h - 24.0).max(100.0);
        let (img_w, img_h, fit, has_size) = match img_size {
            Some((w, h)) => {
                let fit = (max_w / w).min(max_h / h).max(0.001);
                (w, h, fit, true)
            }
            // SVG 等解不出像素尺寸：按适配框等比展示，zoom 相对适配比例。
            None => (max_w, max_h, 1.0, false),
        };
        let actual_mode = actual && has_size;
        let scale = if actual_mode { zoom } else { fit * zoom };
        let block_w = (img_w * scale).max(40.0);
        let block_h = (img_h * scale).max(40.0);
        let can_pan = block_w > card_w - 0.5 || block_h > body_h - 0.5;
        let zoom_text = crate::ui::detail_view::zoom_label(actual_mode, zoom, fit);
        let fit_label = format!(
            "{} ({})",
            if actual_mode { "适应窗口" } else { "实际大小" },
            crate::ui::shortcuts::combo_label("0", cfg!(target_os = "macos"))
        );
        let title = quiet_meta
            .as_ref()
            .and_then(|(_, image)| image.as_ref().map(|i| i.name.clone()))
            .unwrap_or_else(|| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "图片预览".to_string())
            });
        // Quiet 灯箱：上一张/下一张（与正常库 QuickLook 相同的 ←/→ 语义）+ 「i / n」计数。
        let quiet_nav = quiet_meta.as_ref().map(|(ix, _)| (*ix, self.quiet_flat.len()));

        let header = h_flex()
            .flex_shrink_0()
            .h(px(header_h))
            .px(px(12.))
            .gap(px(6.))
            .items_center()
            .border_b_1()
            .border_color(p.divider)
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .items_center()
                    .child(
                        div()
                            .min_w(px(0.))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(title),
                    ),
            );
        let mut header = header;
        if let Some((ix, total)) = quiet_nav {
            header = header
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(6.))
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .child(format!("{} / {}", ix + 1, total)),
                )
                .child(
                    self.snapshot_preview_icon_button("sp:prev", IconName::ChevronLeft, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.quiet_preview_step(-1, cx);
                        })),
                )
                .child(
                    self.snapshot_preview_icon_button("sp:next", IconName::ChevronRight, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.quiet_preview_step(1, cx);
                        })),
                )
                .child(
                    self.snapshot_preview_icon_button(
                        "sp:info",
                        if info_open {
                            IconName::PanelRightClose
                        } else {
                            IconName::PanelRightOpen
                        },
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(st) = &mut this.image_preview {
                            st.info_open = !st.info_open;
                        }
                        cx.notify();
                    })),
                );
        }
        let header = header.child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(3.))
                    .items_center()
                    .child(
                        self.snapshot_preview_icon_button("sp:zoom-out", IconName::ZoomOut, cx)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(st) = &mut this.image_preview {
                                    st.zoom = (st.zoom * 0.9).clamp(0.25, 4.0);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("sp:zoom-pill")
                            .h(px(28.))
                            .px(px(6.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(11.5))
                            .text_color(p.text_secondary)
                            .child(zoom_text)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(st) = &mut this.image_preview {
                                    st.actual = false;
                                    st.zoom = 1.0;
                                    st.pan = point(px(0.), px(0.));
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        self.snapshot_preview_icon_button("sp:zoom-in", IconName::ZoomIn, cx)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(st) = &mut this.image_preview {
                                    st.zoom = (st.zoom * 1.1).clamp(0.25, 4.0);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("sp:fit")
                            .h(px(28.))
                            .px(px(6.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(11.))
                            .text_color(p.text_secondary)
                            .child(fit_label)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(st) = &mut this.image_preview {
                                    st.actual = !st.actual;
                                    st.zoom = 1.0;
                                    st.pan = point(px(0.), px(0.));
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        self.snapshot_preview_icon_button("sp:close", IconName::X, cx)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_image_preview();
                                cx.notify();
                            })),
                    ),
            );

        let body_bg = if p.is_dark {
            crate::palette::mix(p.canvas, p.raised, 0.55)
        } else {
            p.canvas
        };
        let quiet_menu = quiet_meta.as_ref().and_then(|(_, image)| {
            image.as_ref().map(|img| {
                (
                    img.abs_path(
                        self.quiet_gallery_root
                            .as_deref()
                            .unwrap_or_else(|| std::path::Path::new(".")),
                    ),
                    img.name.clone(),
                    img.rel.clone(),
                )
            })
        });
        let image_box = div()
            .id("sp:img")
            .relative()
            .w(px(block_w))
            .h(px(block_h))
            .left(pan.x)
            .top(pan.y)
            .rounded(px(8.))
            .overflow_hidden()
            .shadow(crate::ui::widgets::popup_shadow(p.is_dark))
            .when(quiet_menu.is_some(), |d| {
                let (abs, name, rel) = quiet_menu.clone().expect("checked");
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.context_menu = Some(crate::ContextMenu {
                            kind: ContextMenuKind::QuietPreview {
                                abs: abs.clone(),
                                name: name.clone(),
                                rel: rel.clone(),
                            },
                            pos: ev.position,
                        });
                        cx.notify();
                    }),
                )
            })
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if ev.click_count() >= 2 {
                    if let Some(st) = &mut this.image_preview {
                        st.zoom = if (st.zoom - 1.0).abs() < 0.15 { 2.0 } else { 1.0 };
                        st.actual = false;
                        st.pan = point(px(0.), px(0.));
                    }
                    cx.notify();
                }
            }))
            .child(
                img(path)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(px(8.))
                    .object_fit(ObjectFit::Contain)
                    .image_cache(&self.image_cache),
            );

        let mut body = div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden()
            .rounded_b(px(crate::palette::inner_border_radius(
                crate::palette::RADIUS_DIALOG,
                1.0,
            )))
            .bg(body_bg)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                if let Some(st) = &mut this.image_preview {
                    let dy = match ev.delta {
                        ScrollDelta::Lines(d) => d.y,
                        ScrollDelta::Pixels(d) => d.y.as_f32() / 40.0,
                    };
                    st.zoom = (st.zoom * (1.0 + dy * 0.08)).clamp(0.25, 4.0);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if !can_pan {
                        return;
                    }
                    if let Some(st) = &mut this.image_preview {
                        st.drag = Some(ev.position);
                        st.dragged = false;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                if !can_pan {
                    return;
                }
                if let Some(st) = &mut this.image_preview {
                    if let Some(last) = st.drag {
                        let dx = ev.position.x - last.x;
                        let dy = ev.position.y - last.y;
                        if dx.as_f32().abs() > 2.0 || dy.as_f32().abs() > 2.0 {
                            st.dragged = true;
                        }
                        st.pan = point(st.pan.x + dx, st.pan.y + dy);
                        st.drag = Some(ev.position);
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if let Some(st) = &mut this.image_preview {
                        st.drag = None;
                    }
                    cx.notify();
                }),
            );
        body = body.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(image_box),
        );
        // Quiet 只读信息栏：路径 / 尺寸 / 大小 / 所属文档（可定位到文件管理器）。
        if let Some((ix, image)) = quiet_meta.as_ref() {
            if info_open {
                body = body.child(self.render_quiet_preview_info(*ix, image.as_ref(), cx));
            }
        }

        let card = v_flex()
            .id("sp:card")
            .w(px(card_w))
            .h(px(card_h))
            .rounded(px(crate::palette::RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(crate::ui::widgets::popup_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body);

        let alpha = frame.alpha;
        let scrim_bg = hsla(0., 0., 0.02, (if p.is_dark { 0.50 } else { 0.16 }) * alpha);
        let mut scrim = div()
            .id("sp:scrim")
            .absolute()
            .inset_0()
            .bg(scrim_bg)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    if let Some(st) = &mut this.image_preview {
                        st.drag = None;
                        st.dragged = false;
                    }
                    cx.notify();
                }),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                let dragged = this
                    .image_preview
                    .as_ref()
                    .map(|st| st.dragged)
                    .unwrap_or(false);
                if let Some(st) = &mut this.image_preview {
                    st.drag = None;
                    st.dragged = false;
                }
                if !dragged {
                    this.close_image_preview();
                }
                cx.notify();
            }));
        scrim = scrim.child(
            v_flex()
                .relative()
                .size_full()
                .items_center()
                .justify_center()
                .opacity(alpha)
                .pt(px(frame.translate_y))
                .child(card),
        );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _, cx| {
                        if let Some(st) = &mut this.image_preview {
                            st.drag = None;
                        }
                        cx.notify();
                    }),
                )
                .child(scrim),
        )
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
        if kind != ItemKind::Image {
            return;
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
        if kind != ItemKind::Image {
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
        // 先清 overlay 再释放：释放判定必须看到关闭后的状态（信息栏将重新展示该项）。
        let release = self.overlay.take().map(|ov| ov.index);
        self.clear_quicklook_backdrop();
        if let Some(idx) = release {
            self.release_preview_image(idx);
        }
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
            .or_else(|| self.thumbs.get(&id, 512))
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
                return PreviewAssetState::Ready {
                    path,
                    underlay: None,
                };
            }
            if self.thumbs.failed(&id, 1024) {
                return PreviewAssetState::Missing("动图首帧缩略图生成失败".into());
            }
            return PreviewAssetState::Loading;
        }
        if let Some(reason) = self.orig_failed.get(&id) {
            return PreviewAssetState::Missing(reason.clone());
        }
        if let Some(path) = self.orig_cache.get(&id).cloned() {
            // 原图可能还在后台解码出第一帧：先放大垫上图库网格已解码的 512 缩略图，
            // 解码完成后原图盖住它，点开即有画面（不额外触发 1024 缩略图的全图解码）。
            let underlay = preview_underlay(&path, self.thumb_for(&id, 512));
            return PreviewAssetState::Ready { path, underlay };
        }
        if self.fake_backend {
            return PreviewAssetState::Placeholder;
        }
        // 原图未就绪时先展示图库已有的 512 缩略图，同时只发一次原图请求。
        let thumb = self.thumb_for(&id, 512);
        if !self.orig_pending.contains(&id) && !self.orig_failed.contains_key(&id) {
            let _ = self.original_for_preview(&id);
        }
        match thumb {
            Some(path) => PreviewAssetState::Ready {
                path,
                underlay: None,
            },
            None => PreviewAssetState::Loading,
        }
    }

    fn release_preview_image(&mut self, idx: usize) {
        let Some(path) = self.preview_image_path(idx) else {
            return;
        };
        // 按操作完成后的状态判定：关闭路径必须先把 overlay 清空再调这里。
        // 信息栏将重新展示同一路径（动图/webp 的灯箱资源就是它的 1024 预览）时
        // 不能立刻释放：纹理被 drop 后下一帧整图重新解码，预览闪烁；留给 LRU 淘汰。
        let mode_after = self.overlay.as_ref().map(|ov| ov.mode);
        let sel_id = self.sel_item.as_ref().map(|(id, _, _)| id.as_str());
        let shown_by_inspector = self
            .items
            .get(idx)
            .map(|item| item.id.clone())
            .filter(|id| inspector_shows_after_action(mode_after, id, sel_id))
            .and_then(|id| self.thumbs.peek(&id, 1024));
        if preview_release_allowed(shown_by_inspector.as_deref(), &path) {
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
                    .map(|i| i.kind == ItemKind::Image)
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
            if let Some(ov) = &mut self.overlay {
                ov.zoom = 1.0;
                ov.pan = point(px(0.), px(0.));
            }
            if !is_animated_ext(&it.ext) {
                let _ = self.original_for_preview(&id);
            }
        }
    }

    /// 预览中删除当前素材：GPUI 快捷键与 WebView 转发共用同一条路径。
    ///
    /// - 回收站里删除是彻底清除，先走确认弹窗；
    /// - 普通视图删除后停在原位置（下一条顶上来），最后一条回退上一条，删空则关预览。
    fn delete_current_preview_item(&mut self, cx: &mut Context<Self>) {
        let Some(ov) = self.overlay.as_ref() else {
            return;
        };
        self.space_hold_opened_at = None;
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
            .map(|i| i.kind == ItemKind::Image)
            .collect();
        let target = preview_target_after_removal(ov_idx, &previewable);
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
            // 先清 overlay 再释放：释放判定必须看到关闭后的状态（信息栏将重新展示该项）。
            let release = self.overlay.take().map(|ov| ov.index);
            self.clear_quicklook_backdrop();
            if let Some(idx) = release {
                self.release_preview_image(idx);
            }
        } else if let Some(ov) = &mut self.overlay {
            ov.closing = true;
            let now = Instant::now();
            ov.anim.retarget(0.0, OVERLAY_OUT_MS, Curve::EaseIn, now);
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
            let Some(dest) = crate::pick::save_xml(&default_name).await else {
                #[cfg(target_family = "wasm")]
                let _ = this.update(cx, |this, cx| {
                    this.show_notice("网页演示版不支持导出到 Quiet".to_string());
                    cx.notify();
                });
                #[cfg(not(target_family = "wasm"))]
                let _ = &this;
                return;
            };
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
            NavSel::QuietRepo(id) => self
                .quiet_repos
                .iter()
                .find(|repo| &repo.id == id)
                .map(|repo| repo.name.clone())
                .unwrap_or_else(|| "Quiet 仓库".into()),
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
        self.conds.clear();
        self.search_text.clear();
        self.search_open = false;
        self.search_focused = false;
        self.search_debounce_at = None;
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
        let (mut nav, legacy_uncategorized, legacy_untagged) = nav.normalize_legacy();
        if legacy_uncategorized {
            self.conds.uncategorized = true;
        }
        if legacy_untagged {
            self.conds.untagged = true;
        }
        // 标签 / 文件夹入口统一产出条件芯片（再点一次移除）；侧栏不再维护独立选中态。
        if let NavSel::Tag(tag) = &nav {
            self.conds.toggle_tag(tag);
            nav = NavSel::All;
        }
        if let NavSel::Folder(id) = &nav {
            self.conds.toggle_folder(id);
            nav = NavSel::All;
        }
        // Quiet 仓库里的选中语义属于图库条目，进入特殊视图时收起选区并确保扫描该仓库。
        if let NavSel::QuietRepo(id) = &nav {
            self.selection.clear();
            self.sel_item = None;
            self.sel_items.clear();
            let same_loaded = self.quiet_loaded_repo.as_deref() == Some(id.as_str());
            let ready = matches!(
                self.quiet_gallery,
                ui::quiet_gallery_view::QuietGalleryPhase::Ready(_)
            );
            // 首次进入 / 失联后重试才扫描；已就绪或正在扫的仓库不重复发任务。
            if !same_loaded || (!self.quiet_gallery_pending && !ready) {
                self.request_quiet_repo_scan(&id.clone());
            }
        }
        self.nav = nav;
        if !matches!(self.nav, NavSel::QuietRepo(_)) {
            // 离开视图触发的取消标记为「自动」：马上回来看不到 Ready 时应自动重扫。
            self.quiet_cancel_auto = self.quiet_scan_cancel.is_some();
            self.cancel_quiet_scan();
        }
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
            conds: self.conds.clone(),
        };
        if self.hist_ix < self.hist.len() {
            self.hist.truncate(self.hist_ix);
        }
        if let Some(last) = self.hist.last() {
            if last.nav == snap.nav
                && last.text == snap.text
                && last.sort == snap.sort
                && last.conds == snap.conds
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
        // 历史快照也可能来自升级前：旧导航同样安全回退到「全部」，标签/文件夹折成芯片。
        let (mut nav, legacy_uncategorized, legacy_untagged) = snap.nav.normalize_legacy();
        let mut conds = snap.conds.clone();
        conds.uncategorized |= legacy_uncategorized;
        conds.untagged |= legacy_untagged;
        if let NavSel::Tag(tag) = &nav {
            if !conds.tags.contains(tag) {
                conds.tags.push(tag.clone());
            }
            nav = NavSel::All;
        }
        if let NavSel::Folder(id) = &nav {
            if !conds.folders.contains(id) {
                conds.folders.push(id.clone());
            }
            nav = NavSel::All;
        }
        self.nav = nav;
        self.search_text = snap.text.clone();
        self.sort = snap.sort;
        self.conds = conds;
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

    /// Quiet 仓库行悬停进度：devtools 冻结值（按仓库名）优先，否则取该行 180ms ease-out 补间。
    pub fn quiet_hover_progress(&self, key: &str, repo_name: &str) -> f32 {
        if let Some((name, p)) = &self.quiet_motion_hold.hover {
            if name == repo_name {
                return p.clamp(0., 1.);
            }
        }
        self.quiet_hover_tweens
            .get(key)
            .map(|tw| tw.value(Instant::now()))
            .unwrap_or(0.0)
    }

    /// 该仓库行的一次性入场进度；不在入场中（或已播完）返回 None。
    /// devtools 冻结按仓库名或 id 匹配（E2E 用名字，真实入场记 id）。
    pub fn quiet_enter_progress(&self, repo_id: &str, repo_name: &str) -> Option<f32> {
        if let Some((name, p)) = &self.quiet_motion_hold.enter {
            if name == repo_name || name == repo_id {
                return Some(p.clamp(0., 1.));
            }
        }
        self.quiet_enter
            .as_ref()
            .filter(|(id, _)| id == repo_id)
            .map(|(_, tw)| tw.value(Instant::now()))
    }

    /// 仓库行悬停进出：160–220ms ease-out 只动视觉；减少动态效果时直接落位。
    pub fn set_quiet_row_hover(&mut self, key: &str, hovered: bool, cx: &Context<Self>) {
        if self.quiet_motion_hold.hover.is_some() {
            return;
        }
        let target = if hovered { 1.0 } else { 0.0 };
        let now = Instant::now();
        let tw = self
            .quiet_hover_tweens
            .entry(key.to_string())
            .or_insert_with(|| Tween::new(0.0));
        if cx.reduce_motion() {
            tw.jump(target);
        } else {
            tw.retarget(target, QUIET_HOVER_MS, Curve::EaseOut, now);
        }
    }

    /// 首次导入后的仓库行入场（淡入 + 2px 轻位移，一次即止）；减少动态效果时静置终态。
    pub fn start_quiet_row_entrance(&mut self, repo_id: &str, cx: &Context<Self>) {
        if cx.reduce_motion() {
            self.quiet_enter = None;
            return;
        }
        let mut tw = Tween::new(0.0);
        tw.retarget(1.0, QUIET_ENTER_MS, Curve::EaseOut, Instant::now());
        self.quiet_enter = Some((repo_id.to_string(), tw));
    }

    pub fn set_theme_pref(&mut self, pref: ThemePref, cx: &mut Context<Self>) {
        if self.theme_pref == pref {
            return;
        }
        self.theme_pref = pref;
        apply_theme(self.theme_pref, cx);
        self.palette = resolve_palette(self.theme_pref, cx);
        self.sync_clip_highlights(cx);
        // 设置里「主题外观」滑块与偏好同源：从当前相位接力；减少动态效果时直接落位。
        let theme_target = match self.theme_pref {
            ThemePref::Light => 0.0,
            ThemePref::Dark => 0.5,
            ThemePref::System => 1.0,
        };
        self.settings_theme_slide
            .set(theme_target, cx.reduce_motion(), Instant::now());
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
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
        // 安装进行中 / 即将重启时跳过自动检查；失败与待手动安装仍会定期检查，
        // 以便发现「更新版本」，但同版本由 `check_updates` 阻止自动下载。
        if matches!(
            self.update_state,
            update::State::Installing { .. } | update::State::Restarting { .. }
        ) {
            return;
        }
        if !update::auto_check_due(self.settings.update_checked_at) {
            return;
        }
        self.check_updates(false, false, cx);
    }

    /// 网页演示不连更新服务器：手动检查给出明确提示，自动检查静默忽略。
    #[cfg(target_family = "wasm")]
    pub fn check_updates(&mut self, manual: bool, _force_download: bool, cx: &mut Context<Self>) {
        self.update_state = if manual {
            update::State::Failed("网页演示版不检查更新".to_string())
        } else {
            update::State::Idle
        };
        cx.notify();
    }

    /// 后台检查更新。`manual` 为 true 时失败原因会显示在设置页，否则静默降级。
    /// `force_download` 供「重试安装」使用：安装包已被清理时强制重新下载。
    #[cfg(not(target_family = "wasm"))]
    pub fn check_updates(&mut self, manual: bool, force_download: bool, cx: &mut Context<Self>) {
        // 开发版不参与应用内更新：正式版安装包会覆盖本机开发版，也容易误报「有新版本」。
        if crate::edition::current().is_dev() {
            if manual {
                self.show_notice(crate::edition::DEV_UPDATE_DISABLED.into());
                cx.notify();
            }
            return;
        }
        if self.update_state.is_busy() {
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
        // 捕获「上次失败 / 待手动安装」的版本与状态：自动检查遇到同一版本时不再下载，
        // 手动检查 / 重试不受限制。内存状态被临时覆盖时以落盘记录兜底。
        let blocked = match &self.update_state {
            state @ (update::State::InstallFailed { version, .. }
            | update::State::Ready { version, .. }) => {
                Some((version.clone(), state.clone()))
            }
            _ => {
                let persisted = update_install::load_install_state();
                if let Some(failed) = persisted.failed {
                    let state = update::State::InstallFailed {
                        version: failed.version.clone(),
                        path: failed.installer,
                        message: failed.reason,
                    };
                    Some((failed.version, state))
                } else {
                    persisted.ready.map(|ready| {
                        (
                            ready.version.clone(),
                            update::State::Ready {
                                version: ready.version,
                                path: ready.installer,
                            },
                        )
                    })
                }
            }
        };
        self.update_state = update::State::Checking;
        self.settings.update_checked_at = Some(update::now_secs());
        self.save_preferences();
        cx.notify();

        let api = update::api_url();
        let current = env!("CARGO_PKG_VERSION").to_string();
        // 开启「自动更新」时：发现新版直接后台下载 + 校验 + 静默安装，无需用户点击；
        // 关闭时只提示，胶囊右侧「更新」作为手动入口。
        let auto_download =
            crate::edition::current().auto_update_enabled(self.settings.auto_check_updates);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(update::check(&api, &current, target));
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Some(offer)) => {
                        let same_blocked =
                            blocked.as_ref().map(|(v, _)| v.as_str()) == Some(offer.version.as_str());
                        if !manual && same_blocked {
                            // 同一版本不再自动重试：保留失败 / 待手动安装状态原样展示。
                            this.update_state = blocked
                                .as_ref()
                                .map(|(_, state)| state.clone())
                                .unwrap_or(update::State::Current);
                        } else {
                            // 新版本：旧记录失效，允许新的自动安装。
                            if !same_blocked {
                                update_install::clear_install_state();
                            }
                            let can_auto_install = std::env::current_exe()
                                .map(|exe| {
                                    !matches!(
                                        update_install::plan_auto_install(
                                            std::path::Path::new(&offer.asset.name),
                                            &exe
                                        ),
                                        update_install::AutoInstallPlan::Unsupported(_)
                                    )
                                })
                                .unwrap_or(false);
                            let download = force_download
                                || (auto_download
                                    && update::auto_download_allowed(
                                        can_auto_install,
                                        same_blocked,
                                        force_download,
                                    ));
                            this.update_state = update::State::Available(offer);
                            if download {
                                this.download_update(cx);
                            }
                        }
                    }
                    Ok(None) => {
                        // 已是最新（含手动装过更新版本）：旧记录不再有效。
                        update_install::clear_install_state();
                        this.update_state = update::State::Current;
                    }
                    Err(e) => {
                        this.update_state = if manual {
                            update::State::Failed(e)
                        } else if let Some((_, state)) = blocked.clone() {
                            // 静默检查失败不要吞掉失败 / 待手动安装的展示。
                            state
                        } else {
                            update::State::Idle
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 设置页「重试安装」：优先复用已下载并校验过的安装包；包已被清理时强制重新检查下载。
    pub fn retry_update_install(&mut self, cx: &mut Context<Self>) {
        let Some((version, path)) = (match &self.update_state {
            update::State::InstallFailed { version, path, .. } => {
                Some((version.clone(), path.clone()))
            }
            _ => None,
        }) else {
            return;
        };
        if path.is_file() {
            self.begin_auto_install(version, path, cx);
        } else {
            // 安装包被系统清理：重新走检查 + 下载（同版本也强制下载）。
            self.check_updates(true, true, cx);
        }
    }

    /// 网页演示没有安装包下载。
    #[cfg(target_family = "wasm")]
    pub fn download_update(&mut self, _cx: &mut Context<Self>) {}

    /// 后台下载安装包并按 `SHA256SUMS.txt` 校验；进度事件实时回传侧栏胶囊。
    #[cfg(not(target_family = "wasm"))]
    pub fn download_update(&mut self, cx: &mut Context<Self>) {
        let update::State::Available(offer) = self.update_state.clone() else {
            return;
        };
        let cancel = update::CancelFlag::new();
        self.update_state = update::State::Downloading {
            offer: offer.clone(),
            received: 0,
            total: offer.asset.size,
        };
        cx.notify();
        let dir = update::download_dir();
        let job = offer.clone();
        let (tx, rx) = async_channel::unbounded::<UpdateDownloadMsg>();
        std::thread::spawn(move || {
            let result = update::download_with_progress(&job, &dir, &cancel, &mut |event| {
                let _ = tx.send_blocking(UpdateDownloadMsg::Event(event));
            });
            let _ = tx.send_blocking(UpdateDownloadMsg::Done(result));
        });
        cx.spawn(async move |this, cx| {
            while let Ok(msg) = rx.recv().await {
                let mut finished = false;
                let _ = this.update(cx, |this, cx| match msg {
                    UpdateDownloadMsg::Event(event) => this.apply_download_event(event, cx),
                    UpdateDownloadMsg::Done(result) => {
                        finished = true;
                        this.finish_download(offer.clone(), result, cx);
                    }
                });
                if finished {
                    break;
                }
            }
        })
        .detach();
    }

    /// 把下载线程的进度事件映射进界面状态（下载中 / 校验中）。
    fn apply_download_event(&mut self, event: update::DownloadEvent, cx: &mut Context<Self>) {
        match event {
            update::DownloadEvent::Progress { received, total } => {
                if let update::State::Downloading { offer, .. } = &self.update_state {
                    self.update_state = update::State::Downloading {
                        offer: offer.clone(),
                        received,
                        total: total.or(offer.asset.size),
                    };
                    cx.notify();
                }
            }
            update::DownloadEvent::Verifying => {
                if let update::State::Downloading { offer, .. } = &self.update_state {
                    self.update_state = update::State::Verifying {
                        offer: offer.clone(),
                    };
                    cx.notify();
                }
            }
        }
    }

    /// 下载结束：失败让侧栏胶囊可查看详情；成功直接进入静默安装。
    fn finish_download(
        &mut self,
        offer: update::Offer,
        result: std::result::Result<PathBuf, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(path) => self.begin_auto_install(offer.version, path, cx),
            Err(error) => {
                self.update_state = update::State::Failed(error);
                cx.notify();
            }
        }
    }

    /// 校验通过后自动安装：Windows 交给更新助手，macOS 在后台换包；便携 / 非安装版
    /// 退回「打开安装包位置」的手动兜底（设置页与胶囊都可点）。
    #[cfg(target_family = "wasm")]
    fn begin_auto_install(&mut self, version: String, path: PathBuf, cx: &mut Context<Self>) {
        let _ = (version, path, cx);
    }

    #[cfg(not(target_family = "wasm"))]
    fn begin_auto_install(&mut self, version: String, path: PathBuf, cx: &mut Context<Self>) {
        let current_exe = std::env::current_exe().ok();
        let plan = current_exe
            .map(|exe| update_install::plan_auto_install(&path, &exe))
            .unwrap_or_else(|| {
                update_install::AutoInstallPlan::Unsupported(
                    "无法定位当前可执行文件，请打开安装包位置手动完成安装".to_string(),
                )
            });
        match plan {
            update_install::AutoInstallPlan::WindowsInstaller => {
                match update_install::start_windows_install(&version, &path) {
                    Ok(()) => {
                        // 安装已开始：旧失败 / 待手动记录作废，结果由待办标记回传。
                        update_install::clear_install_state();
                        self.update_state = update::State::Installing {
                            version: version.clone(),
                            path,
                        };
                        cx.notify();
                        self.schedule_quit_after_install(cx);
                    }
                    Err(message) => {
                        update_install::record_install_failure(&version, &path, &message);
                        self.update_state = update::State::InstallFailed {
                            version,
                            path,
                            message,
                        };
                        cx.notify();
                    }
                }
            }
            update_install::AutoInstallPlan::MacDmg => {
                match update_install::start_mac_install(&version, &path) {
                    Ok(plan) => {
                        update_install::clear_install_state();
                        let app_bundle = plan.app_bundle.clone();
                        let ui_version = version.clone();
                        let ui_path = path.clone();
                        self.update_state = update::State::Installing {
                            version: version.clone(),
                            path,
                        };
                        cx.notify();
                        let (tx, rx) = async_channel::bounded(1);
                        std::thread::spawn(move || {
                            let _ = tx.send_blocking(update_install::run_mac_install(&plan));
                        });
                        cx.spawn(async move |this, cx| {
                            let Ok(result) = rx.recv().await else {
                                return;
                            };
                            let _ = this.update(cx, |this, cx| match result {
                                Ok(()) => {
                                    update_install::spawn_mac_relaunch(&app_bundle);
                                    this.update_state = update::State::Restarting {
                                        version: ui_version.clone(),
                                    };
                                    cx.notify();
                                    this.schedule_quit_after_install(cx);
                                }
                                Err(message) => {
                                    // 没换包成功：清掉待办并落盘失败原因，供重启后重试。
                                    update_install::clear_pending();
                                    update_install::record_install_failure(
                                        &ui_version,
                                        &ui_path,
                                        &message,
                                    );
                                    this.update_state = update::State::InstallFailed {
                                        version: ui_version,
                                        path: ui_path,
                                        message,
                                    };
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                    Err(message) => {
                        update_install::record_install_failure(&version, &path, &message);
                        self.update_state = update::State::InstallFailed {
                            version,
                            path,
                            message,
                        };
                        cx.notify();
                    }
                }
            }
            update_install::AutoInstallPlan::Unsupported(reason) => {
                // 落盘「已下载待手动安装」：同版本不再自动下载，重启后仍能看到入口。
                update_install::record_ready_install(&version, &path);
                self.show_notice(reason);
                self.update_state = update::State::Ready { version, path };
                cx.notify();
            }
        }
    }

    /// 展示「正在安装 → 即将重启」，随后退出主进程：
    /// Windows 让更新助手替换文件并由安装器拉起新版；macOS 由已派发的 `open -n` 重启。
    fn schedule_quit_after_install(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(900))
                .await;
            let restarting = this
                .update(cx, |this, cx| {
                    let version = match &this.update_state {
                        update::State::Installing { version, .. }
                        | update::State::Restarting { version } => version.clone(),
                        // 安装状态已被失败等状态替换：不要退出，留下胶囊展示原因。
                        _ => return false,
                    };
                    this.update_state = update::State::Restarting { version };
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !restarting {
                return;
            }
            cx.background_executor()
                .timer(Duration::from_millis(700))
                .await;
            let _ = this.update(cx, |_, cx| cx.quit());
        })
        .detach();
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
        let system_dark = !matches!(
            cx.window_appearance(),
            WindowAppearance::Light | WindowAppearance::VibrantLight
        );
        let next = self
            .theme_pref
            .next_visible(self.palette.is_dark, system_dark);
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
        // 视频卡片始终渲染封面区（无封面时给占位与状态徽章），高度模型必须一致。
        if item.has_cover || item.kind == ItemKind::Video {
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
        // 剪藏的信息栏与图库一样是并排分栏：展开时挤压阅读区，而不是悬浮遮挡。
        let insp = self.inspector_spring.value.max(0.0);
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
                // 信息栏展开时先压缩列表、再压缩阅读区，避免阅读区跌破可读宽度。
                let max_feed = (window_width - sb - insp - 380.0).max(min_feed);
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
        let top_h = TOP_SAFE_H + self.top_banner_extra();
        let mut rows = Vec::new();
        if self.space == AppSpace::Clips {
            rows.push(size(px(self.avail_w), px(self.clips_top_h())));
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
        let is_video = item.map(|i| i.kind == ItemKind::Video).unwrap_or(false);
        let typography = clip.map(|c| c.typography_open).unwrap_or(false);
        let mode_video = is_video && clip.is_some_and(|c| c.video.as_ref().is_some_and(|v| v.ready));
        let hover_tip = crate::snapshot_webview::should_render_reader_hover_tip(
            mode_snapshot || mode_video,
            typography,
            self.popup.is_some(),
        ) && self.hover_intent.open_key().is_some();
        let input = crate::snapshot_webview::OcclusionInput {
            space_clips: self.space == AppSpace::Clips,
            mode_snapshot,
            mode_video,
            loading,
            has_error,
            has_snapshot,
            is_article,
            is_video,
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
            typography,
            bottom_folder: clip.map(|c| c.bottom_folder_open).unwrap_or(false),
            notices: !self.notices.cards.is_empty(),
            hover_tip,
            selection_popover: clip
                .map(|c| {
                    c.view_mode == ui::reader_pane::ReaderViewMode::Clean
                        && (c.pending_sel.is_some() || c.sel_popover_pos.is_some())
                })
                .unwrap_or(false),
            image_preview: self.image_preview.is_some(),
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
        let item_video = item
            .as_ref()
            .map(|i| i.kind == ItemKind::Video)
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
        // 视频已下载且确实落盘：播放页规格；macOS 暂不走内嵌播放（AVPlayer 桩）。
        let video_page = if item_video && crate::snapshot_webview::video_webview_supported() {
            item.as_ref().and_then(|item| {
                let file = clip
                    .and_then(|c| c.video.as_ref())
                    .filter(|video| video.ready)
                    .and_then(|video| video.file.as_deref())
                    .filter(|file| file.is_file())?;
                crate::snapshot_webview::video_page_for(
                    &item.title,
                    item.cover.as_deref(),
                    file,
                    &background,
                )
            })
        } else {
            None
        };

        // 没有快照 / 未打开阅读器 / 离开剪藏空间：立即销毁子进程。
        let destroy = !(self.space == AppSpace::Clips
            && self.clip_reader.is_some()
            && ((item_article && has_snapshot) || video_page.is_some()));
        let frame = crate::snapshot_webview::SnapshotFrame {
            mode_snapshot,
            video: video_page,
            occluded: !self.should_show_webview(),
            release_focus: self.image_preview.is_some(),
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

        // 搜索输入去抖（~160ms）：连续击键只在停顿时发一次查询。
        if let Some(at) = self.search_debounce_at {
            if at.elapsed() >= Duration::from_millis(SEARCH_DEBOUNCE_MS) {
                self.search_debounce_at = None;
                if self.search_text != self.last_query_text {
                    self.request_query(true);
                }
            } else {
                active = true;
            }
        }
        // Ctrl+K 面板：入场/收场弹簧与输入去抖。
        if self.tick_search_panel(dt, cx) {
            active = true;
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

        // Quiet 仓库行微动效：逐行悬停补间与一次性入场都以当前时间为唯一来源，
        // 未播完持续要帧；悬停回落到 0 的行当场回收，入场播完即清。
        if self.quiet_motion_hold.hover.is_none() && !self.quiet_hover_tweens.is_empty() {
            let mut idle_keys = Vec::new();
            for (k, tw) in self.quiet_hover_tweens.iter() {
                if !tw.done(now) {
                    active = true;
                } else if tw.value(now) <= 0.001 {
                    idle_keys.push(k.clone());
                }
            }
            for k in idle_keys {
                self.quiet_hover_tweens.remove(&k);
            }
        }
        if self.quiet_motion_hold.enter.is_none() {
            let mut enter_done = false;
            if let Some((_, tw)) = &self.quiet_enter {
                if tw.done(now) {
                    enter_done = true;
                } else {
                    active = true;
                }
            }
            if enter_done {
                self.quiet_enter = None;
            }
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
        if !self.space_slide.done(now) {
            active = true;
        }
        if !self.reader_seg_slide.done(now) {
            active = true;
        }
        if !self.settings_theme_slide.done(now)
            || !self.settings_space_slide.done(now)
            || !self.settings_lh_slide.done(now)
            || !self.settings_rw_slide.done(now)
        {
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
        // 图片灯箱：宿主失效（切文章/切模式/离开 Quiet 图库）后立即作废；关闭走淡出收尾。
        if let Some(st) = &self.image_preview {
            let still_valid = match &st.anchor {
                ImagePreviewAnchor::Reader { item_id, mode } => {
                    self.space == AppSpace::Clips
                        && self
                            .clip_reader
                            .as_ref()
                            .map(|c| {
                                c.view_mode == *mode
                                    && c.item.as_ref().map(|i| &i.id == item_id).unwrap_or(false)
                            })
                            .unwrap_or(false)
                }
                ImagePreviewAnchor::QuietGallery => {
                    self.space == AppSpace::Gallery && matches!(self.nav, NavSel::QuietRepo(_))
                }
            };
            if !still_valid {
                self.image_preview = None;
                active = true;
            }
        }
        if let Some(st) = &mut self.image_preview {
            if !st.anim.done(now) {
                active = true;
            } else if st.closing {
                self.image_preview = None;
                #[cfg(feature = "devtools")]
                {
                    self.dev_dirty = true;
                }
            }
        }
        if self.snapshot_preview_focus_pending {
            self.snapshot_preview_focus_pending = false;
            if self.image_preview.is_some() {
                self.grid_focus.focus(window, cx);
            }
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

        // 0. Ctrl+K 全局搜索面板：模态吞掉其余按键；shell 的 capture 已先处理导航键，
        // 这里兜底防止漏键触发主界面快捷键。
        if self.search_panel.is_some() {
            self.handle_search_panel_key(ev, window, cx);
            return;
        }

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
        // 0.11 Quiet 仓库选择器：Esc 关闭，其余按键吞掉，不落到主界面快捷键。
        if self.quiet_repo_picker.is_some() {
            if key == "escape" {
                self.close_quiet_repo_picker();
                cx.notify();
            }
            return;
        }
        // 0.12 Quiet 版本历史弹窗：Esc 先退出只读查看，再关弹窗。
        if self.quiet_versions.is_some() {
            if key == "escape" {
                self.quiet_versions_escape();
                cx.notify();
            }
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

        // 0.65 阅读器归档确认气泡：Esc 只收起气泡；未确认的归档绝不执行。
        if let Some(clip) = &mut self.clip_reader {
            if clip.archive_confirm_open && (!cmd || key == "escape") {
                if key == "escape" {
                    clip.archive_confirm_open = false;
                    cx.notify();
                }
                return;
            }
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

        // 0.85 快照正文图片灯箱：Esc 关闭；Quiet 图片支持 ←/→ 切图；单键吞掉，避免落到正文/列表。
        if self.image_preview.is_some() {
            match key {
                "escape" => self.close_image_preview(),
                "left" => self.quiet_preview_step(-1, cx),
                "right" => self.quiet_preview_step(1, cx),
                "0" if !cmd => {
                    if let Some(st) = &mut self.image_preview {
                        st.zoom = 1.0;
                        st.actual = false;
                        st.pan = point(px(0.), px(0.));
                    }
                }
                "0" => {
                    if let Some(st) = &mut self.image_preview {
                        st.actual = !st.actual;
                        st.zoom = 1.0;
                        st.pan = point(px(0.), px(0.));
                    }
                }
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        // 0.9 预览层级快捷键：QuickLook / Detail 分流。
        if self.overlay.is_some() {
            let mode = self.overlay.as_ref().map(|ov| ov.mode);
            // 空格统一走纯状态机：按住/长按连发吞掉；快看图片再按关闭。
            // 预览层的空格一律消费：GPUI 未消费的可打印键会落到 macOS 输入上下文，
            // 触发系统提示音（详情层不响应动作，但同样要吞掉事件）。
            if key == "space" && matches!(mode, Some(PreviewMode::Detail | PreviewMode::QuickLook)) {
                let action = crate::ui::detail_view::space_press_action(
                    mode,
                    None,
                    None,
                    self.items.len(),
                    ev.is_held,
                    self.space_hold_opened_at.is_some(),
                );
                if let crate::ui::detail_view::SpacePress::CloseQuickLook = action {
                    self.close_preview();
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            match mode {
                Some(PreviewMode::Detail) => {
                    match key {
                        "escape" => self.close_preview(),
                        "left" => self.preview_step(-1, cx),
                        "right" => self.preview_step(1, cx),
                        "f" if !cmd => {
                            // 预留：不再有星标动作，吞掉裸 F 避免落到输入上下文。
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
                        "?" if !cmd => self.open_shortcuts(window, cx),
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
                            // 预留：不再有星标动作，吞掉裸 F 避免落到输入上下文。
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
                        "?" if !cmd => self.open_shortcuts(window, cx),
                        _ => {}
                    }
                    cx.notify();
                    return;
                }
                _ => {}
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

        // 0.45 阅读目录展开时，Esc 先收起目录，不穿透到阅读区与划词选择。
        if key == "escape" {
            if let Some(clip) = &mut self.clip_reader {
                if clip.toc_open() {
                    clip.toc_pinned = false;
                    clip.toc_hovered = false;
                    clip.toc_dismissed = true;
                    cx.notify();
                    return;
                }
            }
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
        // 空格属于预览交互，无论最终是否打开快看（无目标、长按连发等）都由应用消费：
        // GPUI 未消费的可打印键会落到 macOS 输入上下文，触发系统提示音。
        if self.space == AppSpace::Gallery
            && !matches!(self.nav, NavSel::QuietRepo(_))
            && key == "space"
            && self.overlay.is_none()
            && !cmd
            && !mods.shift
            && !mods.alt
        {
            cx.stop_propagation();
            if !ev.is_held {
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
                    )
                {
                    self.open_quicklook_from_gallery(ix, window, cx);
                    cx.notify();
                }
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
                    // 剪藏信息栏可固定：Esc 先收起它，再按一次才清文章选中。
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
                if self.quiet_gallery_active() {
                    // Quiet 图库是只读浏览视图：Enter 不打开图库条目，也不产生隐藏选中。
                } else if self.space == AppSpace::Gallery {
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
                if !self.quiet_gallery_active() {
                    self.selection = self.items.iter().map(|i| i.id.clone()).collect();
                    self.anchor_ix = if self.items.is_empty() { None } else { Some(0) };
                    self.load_selection();
                }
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
                // 剪贴板只有文本且含「视频类」链接时走粘贴秒存；其余保持原图片导入逻辑。
                if !self.paste_video_link(cx) {
                    let target_folder = self.current_folder_id();
                    self.import_from_clipboard(target_folder, cx);
                }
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
            "k" if cmd && !mods.alt && !mods.shift => {
                self.open_search_panel(window, cx);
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
                if !self.quiet_gallery_active() && !self.selection.is_empty() {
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
    /// macOS 走系统红绿灯，网页演示版保持 macOS 视觉（侧栏左上角装饰性交通灯），
    /// 两者都不进入此函数。
    #[cfg(not(any(target_os = "macos", target_family = "wasm")))]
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

    /// macOS 走系统红绿灯；网页演示版由侧栏左上角绘制同款装饰性交通灯，
    /// 右上角不显示任何 Windows 窗口按钮。
    #[cfg(any(target_os = "macos", target_family = "wasm"))]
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
        #[cfg(feature = "devtools")]
        {
            self.dev_scale = window.scale_factor();
        }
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
        let sel_popover = self.render_selection_popover(cx);
        let root_popup = self.render_root_popup(window, cx);
        let ctx_menu = self.render_context_menu(window, cx);
        let overlay = self.render_overlay(window, cx);
        let snapshot_image = self.render_image_preview(cx);
        let reader = self.render_reader(window, cx);
        let settings_dlg = self.render_settings_modal(window, cx);
        let shortcuts = self.render_shortcuts_overlay(cx);
        let quiet_dlg = self.render_quiet_export_dialog(window, cx);
        let quiet_versions_dlg = self.render_quiet_versions_dialog(window, cx);
        let quiet_repo_picker = self.render_quiet_repo_picker(window, cx);
        let dialog = self.render_dialog(window, cx);
        let search_panel = self.render_search_panel(window, cx);
        let welcome = self.render_welcome(window, cx);
        let window_controls = self.render_window_controls(window, cx);
        let drag = self.render_drag_overlay(self.drag_count);

        // devtools：真实交互（开合检查器 / 切条目 / 清空检查器等）后节流重写状态文件。
        #[cfg(feature = "devtools")]
        if self.dev_dirty {
            self.dev_dirty = false;
            devtools::touch_state(self, cx);
        }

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
        // 网页演示版画布真透明：侧栏区域直接露出 iframe 外的毛玻璃背板；
        // 桌面端继续走系统原生毛玻璃 / 实色回退。
        #[cfg(target_family = "wasm")]
        let root_bg = crate::palette::transparent();
        #[cfg(not(target_family = "wasm"))]
        let root_bg = crate::palette::glass_window(&self.palette, is_fullscreen);
        let mut root = h_flex()
            .size_full()
            .bg(root_bg)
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
            ));
        if crate::palette::glass_enabled() && !is_fullscreen {
            // 玻璃模式根窗整层透明：列间缝隙与 1px 分隔线下方原本是透空的，
            // Windows 系统模糊不可用时桌面会从缝里直接透出成亮线。垫一层与画布同色的
            // 不透明基底；左缘压进侧栏 1px 盖住侧栏右缘分隔线，其余三边外扩 2px
            // 让窗口边缘抗锯齿像素也落在实体底色上。
            let live_sidebar_w = if is_clips && self.clip_focus_mode {
                0.0
            } else {
                self.sidebar_spring.value.clamp(0.0, 400.0)
            };
            let base_left = crate::palette::glass_base_left(live_sidebar_w);
            root = root.child(
                div()
                    .absolute()
                    .top(px(-2.))
                    .bottom(px(-2.))
                    .left(px(base_left))
                    .right(px(-2.))
                    .bg(self.palette.canvas),
            );
        }
        root = root
            .child(sidebar)
            .children(sb_splitter)
            .child(content);

        if let Some(rp) = reader_pane {
            // 剪藏三栏：列表 | 阅读区 | 信息栏（并排分栏，展开时把阅读区挤窄，绝不遮挡正文）。
            root = root.children(feed_splitter).child(rp).child(inspector);
        } else {
            root = root.child(inspector);
            return div()
                .size_full()
                .relative()
                .child(root)
                .children(root_popup)
                .children(drag)
                .children(dialog)
                .children(search_panel)
                .children(overlay)
                .children(snapshot_image)
                .children(ctx_menu)
                .children(reader)
                .children(settings_dlg)
                .children(shortcuts)
                .children(quiet_dlg)
                .children(quiet_versions_dlg)
                .children(quiet_repo_picker)
                .children(welcome)
                .children(notice_layers)
                .children(window_controls);
        }

        div()
            .size_full()
            .relative()
            .child(root)
            .children(sel_popover)
            .children(root_popup)
            .children(drag)
            .children(dialog)
            .children(search_panel)
            .children(overlay)
            .children(snapshot_image)
            .children(ctx_menu)
            .children(reader)
            .children(settings_dlg)
            .children(shortcuts)
            .children(quiet_dlg)
            .children(quiet_versions_dlg)
            .children(quiet_repo_picker)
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
    #[cfg(target_family = "wasm")]
    {
        // 随演示包分发的 Inter；CJK 由浏览器 Canvas 文本回退绘制。
        "Inter"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_family = "wasm")))]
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
    #[cfg(target_family = "wasm")]
    crate::web::sync_page_theme(p.is_dark);
    Theme::update(cx, |t| {
        t.font_family = platform_font_family().into();
        t.font_size = px(13.);
        // macOS 原生液态玻璃与网页真透明演示下，gpui-component 的 RootPlugin 用
        // `t.colors.background` 铺满整窗；必须设为透明才能让底层系统玻璃 /
        // iframe 毛玻璃背板真正透出（各内容区仍各自显式绘制实色底）。
        t.colors.background =
            if crate::palette::glass_enabled() || cfg!(target_family = "wasm") {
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

/// 桌面端入口（原生窗口 + 本地图库 + 本地桥 + 自动更新）。
#[cfg(not(target_family = "wasm"))]
pub fn run_desktop() {
    // Windows 自动更新助手：以无窗口模式等待旧进程退出、静默运行安装包并处理结果。
    // 必须在日志/GPUI 初始化之前分流，避免助手进程创建窗口或写入界面日志。
    #[cfg(target_os = "windows")]
    if let Some(code) = update_install::windows_helper_entry() {
        std::process::exit(code);
    }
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

    // macOS：最小化 / ⌘H 后点 Dock 图标（或再次双击 .app）由系统发
    // applicationShouldHandleReopen，gpui-pre 只在应用注册 on_reopen 后才通告。
    // 不注册则窗口永远留在 Dock；其它平台无此事件，只有 install 收口 mac。
    #[cfg(target_os = "macos")]
    macos_reopen::install(&app);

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
        inspector_shows_after_action, original_needs_request, preview_index_after_refresh,
        preview_release_allowed, preview_target_after_removal, preview_underlay,
        selection_already_loaded, selection_all_archived, selection_keeps_stale_content, ItemId,
        ItemStatus, PreviewMode,
    };

    fn ids(list: &[&str]) -> Vec<ItemId> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn detail_close_keeps_texture_for_inspector_reuse() {
        // 关闭详情后 overlay 为 None，信息栏会重新展示该项：判定必须为真（不释放）。
        assert!(inspector_shows_after_action(None, "a", Some("a")));
        // 详情仍开着：信息栏不可见，按原行为允许释放。
        assert!(!inspector_shows_after_action(
            Some(PreviewMode::Detail),
            "a",
            Some("a")
        ));
        // 快看仍开着：信息栏可见，命中同一项时同样不能释放。
        assert!(inspector_shows_after_action(
            Some(PreviewMode::QuickLook),
            "a",
            Some("a")
        ));
        // 检查器命中的不是该项（或尚未加载）：与信息栏无关，允许释放。
        assert!(!inspector_shows_after_action(None, "a", Some("b")));
        assert!(!inspector_shows_after_action(None, "a", None));
    }

    #[test]
    fn quicklook_switch_keeps_stale_inspector_content() {
        // 仅快看内切图保留旧内容到回包；详情/无浮层路径照旧先清空显示「加载中…」。
        assert!(selection_keeps_stale_content(Some(PreviewMode::QuickLook)));
        assert!(!selection_keeps_stale_content(Some(PreviewMode::Detail)));
        assert!(!selection_keeps_stale_content(None));
    }

    #[test]
    fn reselect_same_item_skips_inspector_reload() {
        let single = ids(&["a"]);
        // 快看开/切会重选当前项：同一项且检查器已加载时跳过，避免预览熄灭重建。
        assert!(selection_already_loaded(&single, Some("a"), "a"));
        // 检查器还没加载该项（刚打开图库/上次失败）时必须重新发请求。
        assert!(!selection_already_loaded(&single, None, "a"));
        assert!(!selection_already_loaded(&single, Some("b"), "a"));
        // 多选、空选区一律走重载。
        assert!(!selection_already_loaded(&ids(&["a", "b"]), Some("a"), "a"));
        assert!(!selection_already_loaded(&[], Some("a"), "a"));
    }

    #[test]
    fn preview_release_skips_paths_still_shown_by_inspector() {
        let shared = std::path::PathBuf::from("/lib/cache/thumb-1024.jpg");
        // 信息栏还在展示同一路径时释放 = 下一帧整图重新解码（闪烁），必须拒绝。
        assert!(!preview_release_allowed(Some(shared.as_path()), &shared));
        // 原图/512 与信息栏的 1024 预览不同路径，正常释放。
        assert!(preview_release_allowed(
            Some(shared.as_path()),
            std::path::Path::new("/lib/files/original.jpg")
        ));
        // 信息栏没有展示（未选中/详情模式）：正常释放。
        assert!(preview_release_allowed(None, &shared));
    }

    #[test]
    fn preview_underlay_uses_thumbnail_only_when_it_differs() {
        let original = std::path::PathBuf::from("/lib/files/original.jpg");
        // 缩略图与主图不同：垫底，先出低清首帧。
        assert_eq!(
            preview_underlay(
                &original,
                Some(std::path::PathBuf::from("/lib/cache/thumb-512.jpg"))
            ),
            Some(std::path::PathBuf::from("/lib/cache/thumb-512.jpg"))
        );
        // 没有缩略图：不垫底（维持原加载提示/兜底逻辑）。
        assert_eq!(preview_underlay(&original, None), None);
        // 主图本身就是缩略图（动图首帧等）：不重复垫同一张。
        assert_eq!(preview_underlay(&original, Some(original.clone())), None);
    }

    #[test]
    fn preview_advances_by_one_after_removal() {
        // [V0, V1, V2, V3] 删 V1：后面的项整体前移，预览停在原位置（新的 V2）。
        let all_previewable = [true, true, true, true];
        assert_eq!(preview_target_after_removal(1, &all_previewable), Some(1));
        assert_eq!(preview_target_after_removal(0, &all_previewable), Some(0));
        // 删最后一条：回退到上一条，不能越界。
        assert_eq!(preview_target_after_removal(3, &all_previewable), Some(2));
        // 中间夹着文章：顺延到下一条可预览项（下标已按删除后折算）。
        let mixed = [true, false, true, false];
        // 删第 0 条后，第 2 条前移到 1。
        assert_eq!(preview_target_after_removal(0, &mixed), Some(1));
        // 当前之后没有可预览项：回退。
        assert_eq!(preview_target_after_removal(2, &mixed), Some(0));
        // 只有自己可预览：删完就关预览。
        assert_eq!(preview_target_after_removal(0, &[true, false]), None);
        // 越界不 panic。
        assert_eq!(preview_target_after_removal(9, &all_previewable), None);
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

#[cfg(test)]
mod theme_tests {
    use super::ThemePref;

    fn resolved(pref: ThemePref, system_dark: bool) -> bool {
        match pref {
            ThemePref::Light => false,
            ThemePref::Dark => true,
            ThemePref::System => system_dark,
        }
    }

    #[test]
    fn cycle_skips_system_step_when_it_looks_identical() {
        // 深色系统 + 深色：下一档 System 仍是深色，必须直接切到 Light。
        assert_eq!(ThemePref::Dark.next_visible(true, true), ThemePref::Light);
        // 浅色系统 + 深色：System 变成浅色，正是可见的一次切换。
        assert_eq!(
            ThemePref::Dark.next_visible(true, false),
            ThemePref::System
        );
        assert_eq!(ThemePref::System.next_visible(true, true), ThemePref::Light);
        assert_eq!(
            ThemePref::System.next_visible(false, false),
            ThemePref::Dark
        );
        assert_eq!(ThemePref::Light.next_visible(false, true), ThemePref::Dark);
        assert_eq!(ThemePref::Light.next_visible(false, false), ThemePref::Dark);
    }

    #[test]
    fn every_single_click_changes_appearance() {
        for (current, dark_now) in [
            (ThemePref::Light, false),
            (ThemePref::Dark, true),
            (ThemePref::System, false),
            (ThemePref::System, true),
        ] {
            for system_dark in [false, true] {
                if resolved(current, system_dark) != dark_now {
                    continue;
                }
                let next = current.next_visible(dark_now, system_dark);
                assert_ne!(
                    resolved(next, system_dark),
                    dark_now,
                    "{current:?}（system_dark={system_dark}）一次点击必须产生可见变化"
                );
            }
        }
    }
}

#[cfg(test)]
mod drag_ghost_tests {
    use super::{card_ghost_cover_frac, drag_ghost_geometry, drag_pill_pad};
    use gpui_kit::{point, px};

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    /// 幽灵 0.9× 源盒居中：按压点在幽灵内的相对位置 = 按压点 − 内缩，
    /// 源盒中心必须映射到幽灵中心，四角映射到幽灵四角（起拖无跳变）。
    #[test]
    fn thumb_ghost_covers_source_box_center() {
        for (src_w, src_h) in [(200., 120.), (360., 208.), (34., 34.)] {
            let (w, h, pad_x, pad_y) = drag_ghost_geometry(src_w, src_h);
            assert!(approx(w, src_w * 0.9) && approx(h, src_h * 0.9));
            assert!(approx(pad_x * 2. + w, src_w) && approx(pad_y * 2. + h, src_h));
            // 源盒中心 → 幽灵中心
            assert!(approx(src_w / 2. - pad_x, w / 2.));
            assert!(approx(src_h / 2. - pad_y, h / 2.));
            // 幽灵边界对应的源盒点 → 幽灵四角
            for (x, y) in [
                (pad_x, pad_y),
                (pad_x + w, pad_y),
                (pad_x, pad_y + h),
                (pad_x + w, pad_y + h),
            ] {
                let gx = x - pad_x;
                let gy = y - pad_y;
                assert!(
                    approx(gx, 0.) || approx(gx, w),
                    "边界点水平方向必须落在幽灵边缘：{gx} vs {w}"
                );
                assert!(
                    approx(gy, 0.) || approx(gy, h),
                    "边界点垂直方向必须落在幽灵边缘：{gy} vs {h}"
                );
            }
        }
    }

    /// 文字幽灵按按压偏移贴光标：幽灵左上角 = 光标 + (16, 8)，全程恒定。
    #[test]
    fn pill_ghost_trails_cursor_by_constant_offset() {
        assert_eq!(
            drag_pill_pad(point(px(40.), px(80.))),
            point(px(56.), px(88.))
        );
        assert_eq!(drag_pill_pad(point(px(0.), px(0.))), point(px(16.), px(8.)));
    }

    /// 剪藏卡片幽灵：只有「有封面且缩略图就绪」才画封面条，否则退化为标题卡。
    #[test]
    fn card_ghost_cover_only_when_thumb_ready() {
        // 有封面 + 缩略图就绪：封面条占比 = 封面高 / 卡片高。
        assert!(approx(
            card_ghost_cover_frac(true, true, 126., 190.),
            126. / 190.
        ));
        // 无封面 / 缩略图未就绪 / 卡片高为 0：一律标题卡。
        assert_eq!(card_ghost_cover_frac(false, true, 126., 190.), 0.);
        assert_eq!(card_ghost_cover_frac(true, false, 126., 190.), 0.);
        assert_eq!(card_ghost_cover_frac(true, true, 126., 0.), 0.);
        // 异常封面高被夹到 [0, 1]。
        assert_eq!(card_ghost_cover_frac(true, true, 400., 190.), 1.);
    }

    /// 统一 10px 圆角：封面按「外半径 − 1px 边框」裁切，四角与普通卡片一致。
    #[test]
    fn ghost_radius_is_locked_to_10() {
        assert_eq!(super::DRAG_GHOST_RADIUS, 10.);
        assert!(approx(
            crate::palette::inner_border_radius(super::DRAG_GHOST_RADIUS, 1.0),
            9.
        ));
    }
}

#[cfg(test)]
mod folder_color_tests {
    // 不能 `use super::*`：会把 `gpui_kit::*` 里的测试宏带进来遮住 `#[test]`。
    use super::{Job, ScopeFilter, folder_resync_job_after_failure};

    #[test]
    fn failed_ops_only_resync_folders_for_color_changes() {
        assert!(matches!(
            folder_resync_job_after_failure("set_folder_color", ScopeFilter::Gallery),
            Some(Job::Folders(Some(ScopeFilter::Gallery)))
        ));
        assert!(
            folder_resync_job_after_failure("rename_folder", ScopeFilter::Clips).is_none(),
            "其它失败操作没有乐观值，不该重拉文件夹"
        );
        assert!(folder_resync_job_after_failure("trash", ScopeFilter::Clips).is_none());
    }

    #[test]
    fn folder_tint_for_uses_custom_color_and_hash_fallback() {
        use crate::palette::{folder_color, hex_to_hsla};
        use gpui_kit::Hsla;

        fn folder(id: &str, color: Option<&str>) -> super::Folder {
            super::Folder {
                id: id.to_string(),
                name: id.to_string(),
                parent: None,
                color: color.map(str::to_string),
                item_count: 0,
            }
        }
        fn assert_same(actual: Hsla, expected: Hsla) {
            assert_eq!(
                (actual.h, actual.s, actual.l, actual.a),
                (expected.h, expected.s, expected.l, expected.a)
            );
        }

        let folders = [
            folder("fld_custom", Some("#3B82F6")),
            folder("fld_plain", None),
        ];
        assert_same(
            super::folder_tint_for(&folders, "fld_custom"),
            hex_to_hsla("#3B82F6"),
        );
        assert_same(
            super::folder_tint_for(&folders, "fld_missing"),
            folder_color("fld_missing"),
        );
        assert_same(
            super::folder_tint_for(&folders, "fld_plain"),
            folder_color("fld_plain"),
        );
    }
}

#[cfg(test)]
mod conditions_tests {
    // 条件状态唯一性：所有入口共用一份 Conditions；清空只有一个语义。
    use super::{Conditions, ItemKind};

    #[test]
    fn toggle_is_dedupe_and_removable() {
        let mut c = Conditions::default();
        assert!(c.toggle_tag("灵感"));
        assert!(c.has_tag("灵感"));
        assert!(!c.toggle_tag("灵感"));
        assert!(!c.has_tag("灵感"));

        assert!(c.toggle_folder("fld_1"));
        assert!(c.has_folder("fld_1"));
        assert!(!c.toggle_folder("fld_1"));

        assert!(c.toggle_color("#123456"));
        assert!(!c.toggle_color("#123456"));
        assert!(c.toggle_ext("png"));
        assert!(!c.toggle_ext("png"));
    }

    #[test]
    fn count_covers_every_chip_kind_and_clear_removes_all() {
        let mut c = Conditions::default();
        c.toggle_tag("a");
        c.toggle_folder("f");
        c.toggle_kind(ItemKind::Image);
        c.toggle_color("#000000");
        c.toggle_ext("jpg");
        c.uncategorized = true;
        c.untagged = true;
        assert_eq!(c.count(), 7);
        assert!(!c.is_empty());
        c.clear();
        assert_eq!(c.count(), 0);
        assert!(c.is_empty());
    }

    #[test]
    fn toggling_same_kind_twice_returns_to_unrestricted() {
        let mut c = Conditions::default();
        assert!(c.toggle_kind(ItemKind::Image));
        assert_eq!(c.kinds, vec![ItemKind::Image]);
        assert!(!c.toggle_kind(ItemKind::Image));
        assert!(c.kinds.is_empty());
    }
}
