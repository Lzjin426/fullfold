//! 「导出到 Quiet」弹窗：
//! 自动调用本机 `quiet` CLI 列举 Quiet 库与多级文件夹树，支持搜索文件夹、新建子文件夹、
//! 选择是否附带划词高亮与批注、导入后在 Quiet 中打开；若本机未装 CLI 则给出按平台的引导，
//! 单篇文章仍保留手动导出 `.xml` 的兜底入口。
//!
//! 视觉与 `settings_modal.rs` 同源：同一套 `RADIUS_*` / `Palette` token、同心圆角、
//! 设置风格卡片与 iOS 开关，不另造第二套风格。

use std::collections::HashSet;
use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::api::{ItemId, ItemKind};
use crate::bg::Job;
use crate::palette::{
    alpha_mul, Palette, RADIUS_CARD, RADIUS_CHIP, RADIUS_CONTROL, RADIUS_DIALOG,
};
use crate::quiet_cli::{QuietFolder, QuietLibrary};
use crate::state::quiet_integration::QUIET_TWO_WAY_SYNC_ENABLED;
use crate::ui::widgets::*;
use crate::AppView;

fn cli_missing_help() -> &'static str {
    crate::i18n::t(crate::platform::caps().quiet_cli_missing_help)
}

/// 导出三图标轨悬停状态机：移入若未锁定且未导出则展开并作废旧延迟；移出解锁并返回待触发延迟代次。
pub(crate) fn export_ribbon_on_hover(
    open: &mut bool,
    locked: &mut bool,
    leave_seq: &mut u64,
    exporting: bool,
    hovered: bool,
) -> (bool, Option<u64>) {
    *leave_seq = leave_seq.wrapping_add(1);
    if hovered {
        if !exporting && !*locked {
            *open = true;
            return (true, None);
        }
        (false, None)
    } else {
        *locked = false;
        (false, (*open).then_some(*leave_seq))
    }
}

/// 140ms 延迟收回定时器到期：仅当代次仍匹配且处于展开态时收回，避免快速折返误收。
pub(crate) fn export_ribbon_on_leave_timer(
    open: &mut bool,
    leave_seq: u64,
    timer_seq: u64,
) -> bool {
    if leave_seq == timer_seq && *open {
        *open = false;
        true
    } else {
        false
    }
}

/// 点击切换导出目标：作废旧延迟、立即收起并锁定，防止光标仍停留在轨内时反复撑开。
pub(crate) fn export_ribbon_on_select(open: &mut bool, locked: &mut bool, leave_seq: &mut u64) {
    *leave_seq = leave_seq.wrapping_add(1);
    *open = false;
    *locked = true;
}

/// 导出三图标轨名称提示：仅展开、未锁定且悬停进度 > 0.05 时显示，坐标跟随当前插值 X。
pub(crate) fn export_ribbon_tooltip<'a>(
    expanded: bool,
    exporting: bool,
    ribbon_x: f32,
    hover: f32,
    label: &'a str,
) -> Option<(f32, &'a str)> {
    if expanded && !exporting && hover > 0.05 {
        Some((ribbon_x + 17.0, label))
    } else {
        None
    }
}

/// 计算导出三图标轨在给定选中下标与展开态下的目标 `(容器宽, [x0, x1, x2])`。
pub(crate) fn export_ribbon_layout(selected_ix: usize, expanded: bool) -> (f32, [f32; 3]) {
    let w = if expanded {
        114.0
    } else if selected_ix < 2 {
        88.0
    } else {
        82.0
    };
    let mut xs = [0.0f32; 3];
    for (i, slot) in xs.iter_mut().enumerate() {
        *slot = if expanded {
            i as f32 * 40.0
        } else {
            i as f32 * 24.0 + if i > selected_ix { 6.0 } else { 0.0 }
        };
    }
    (w, xs)
}

impl QuietExportDialog {
    /// 从当前正在显示的像素位置连续重设三图标与容器宽度目标；减少动态效果时瞬时落位。
    pub(crate) fn retarget_export_ribbon(&mut self, reduce_motion: bool, now: web_time::Instant) {
        let expanded = !self.target_ribbon_locked && self.target_ribbon_open;
        let (w, xs) = export_ribbon_layout(self.target.index(), expanded);
        if reduce_motion {
            self.target_ribbon_w.jump(w);
            for (tw, x) in self.target_ribbon_x.iter_mut().zip(xs) {
                tw.jump(x);
            }
        } else {
            use crate::motion::{Curve, EXPORT_RIBBON_SLIDE_MS};
            self.target_ribbon_w
                .retarget(w, EXPORT_RIBBON_SLIDE_MS, Curve::ExportRibbon, now);
            for (tw, x) in self.target_ribbon_x.iter_mut().zip(xs) {
                tw.retarget(x, EXPORT_RIBBON_SLIDE_MS, Curve::ExportRibbon, now);
            }
        }
    }

    pub(crate) fn target_ribbon_done(&self, now: web_time::Instant) -> bool {
        self.target_ribbon_w.done(now) && self.target_ribbon_x.iter().all(|tw| tw.done(now))
    }
}

pub(crate) struct QuietExportDialog {
    pub ids: Vec<ItemId>,
    /// 当前导出目标：Quiet 或 Obsidian（同一套弹窗状态与外壳）。
    pub target: ExportTarget,
    /// Obsidian 目标专属状态（库、子文件夹、搜索与新建）。
    pub obsidian: ObsidianExportState,
    /// 「自选文件夹」目标选中的本机目录（仅存弹窗生命周期内，不改核心配置格式）。
    pub folder_dir: Option<PathBuf>,
    /// 各导出目标独立标题草稿，切换 Quiet / Obsidian / 文件夹互不串扰。
    pub target_titles: [String; 3],
    /// 顶部三图标目标轨是否悬停展开；选中后立即锁定收回，移出轨后解锁。
    pub target_ribbon_open: bool,
    pub target_ribbon_locked: bool,
    /// 三枚导出目标图标各自的连续显示 X 坐标（支持快速折返与切换目标时 215ms FLIP 连续换位）。
    pub target_ribbon_x: [crate::motion::Tween; 3],
    /// 目标轨容器连续显示宽度。
    pub target_ribbon_w: crate::motion::Tween,
    /// 移出后 140ms 延迟收回的取消代次（重新悬停或点击即递增作废旧定时器）。
    pub target_ribbon_leave_seq: u64,
    pub title_input: Entity<InputState>,
    pub search_input: Entity<InputState>,
    pub search_text: String,
    /// 标题框 / 搜索框是否持有焦点：裸 Enter 不误触导出的判定依据。
    pub title_focused: bool,
    pub search_focused: bool,
    pub _subs: Vec<Subscription>,
    pub cli_bin: Option<PathBuf>,
    pub loading_libs: bool,
    pub loading_folders: bool,
    pub exporting: bool,
    /// 内联新建子文件夹进行中（防连按 Enter 重复 mkdir）。
    pub creating_folder: bool,
    pub error: Option<String>,
    pub libraries: Vec<QuietLibrary>,
    pub selected_lib: String,
    /// 选中库的唯一标识（优先库根路径 `root`，同名库互不冲突）。
    pub selected_lib_path: String,
    pub folders: Vec<QuietFolder>,
    pub selected_folder: String,
    /// 目录树中用户手动翻转默认展开态的节点 key。
    pub folder_toggled: HashSet<String>,
    pub include_highlights: bool,
    pub open_after: bool,
    /// 库下拉菜单展开：Esc 先收菜单，再关内联新建，最后才关弹窗。
    pub lib_menu_open: bool,
    /// Quiet 存放目录选择面板是否展开（与 Obsidian 的存放目录下拉一致）。
    pub folder_picker_open: bool,
    pub new_folder_input: Option<(Entity<InputState>, Subscription)>,
    /// 单篇文章已关联 Quiet：弹窗变为状态卡（打开 / 解除关联），不再新建文档。
    pub linked: Option<crate::api::QuietDoc>,
    /// 关联的文档已失联（被删除或改名）：主操作换成「重新关联」。
    pub lost: bool,
    /// 由「重新关联」进入：导入时允许覆盖旧的关联指针（新建文档后重绑）。
    pub relink: bool,
    /// 失联后选择「重新指定已有文档」：展开搜索框与结果列表。
    pub link_existing: bool,
    pub link_input: Option<(Entity<InputState>, Subscription)>,
    pub link_query: String,
    pub link_loading: bool,
    pub link_results: Vec<crate::quiet_cli::QuietDocHit>,
    pub link_error: Option<String>,
    /// 重连命中多个同名仓库且缺失库根时，由用户显式选择目标仓库。
    pub link_ambiguous: Option<(crate::quiet_cli::QuietDocHit, Vec<QuietLibrary>)>,
    /// 批量导出进度：已处理 / 总数 / 当前标题。
    pub export_done: usize,
    pub export_total: usize,
    pub export_current: String,
}

/// 「已关联」状态卡只属于双向同步；单向导出模式下一律走普通导出表单。
pub(crate) fn quiet_linked_status_visible(two_way_sync: bool, linked: bool) -> bool {
    two_way_sync && linked
}

// ---------- 纯状态机（可单测，不依赖 GPUI 上下文） ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EscAction {
    /// 只收起内联新建子文件夹输入框。
    CancelNewFolder,
    /// 只收起库下拉菜单。
    CloseLibMenu,
    /// 导出中：忽略 Esc，绝不关闭弹窗。
    Ignore,
    Close,
}

/// 分层 Esc：先关内联输入 / 库菜单，再关弹窗；导出中一律忽略。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn esc_action(
    exporting: bool,
    new_folder_open: bool,
    lib_menu_open: bool,
) -> EscAction {
    if exporting {
        EscAction::Ignore
    } else if new_folder_open {
        EscAction::CancelNewFolder
    } else if lib_menu_open {
        EscAction::CloseLibMenu
    } else {
        EscAction::Close
    }
}

/// 导出流程进行中禁止关闭弹窗（X / 遮罩 / Esc 同一判定）。
pub(crate) fn can_close(exporting: bool) -> bool {
    !exporting
}

/// Enter 是否应当提交导出：
/// - 导出中 / 内联新建目录未收口 → 一律不提交；
/// - `Cmd/Ctrl+Enter` 总是提交；
/// - 裸 Enter 只在没有输入框持有焦点时提交，避免搜索框/输入法选词被误触发。
pub(crate) fn enter_submits(
    cmd: bool,
    input_focused: bool,
    exporting: bool,
    new_folder_open: bool,
) -> bool {
    if exporting || new_folder_open {
        return false;
    }
    cmd || !input_focused
}

pub(crate) fn normalize_query(q: &str) -> String {
    q.trim().to_lowercase()
}

/// 库的唯一标识：优先使用物理路径 `root`，路径为空时退回库名。
pub(crate) fn library_key(lib: &QuietLibrary) -> &str {
    if !lib.path.is_empty() {
        lib.path.as_str()
    } else {
        lib.name.as_str()
    }
}

/// 是否存在多个同名的 Quiet 仓库。
pub(crate) fn has_duplicate_library_name(libs: &[QuietLibrary], name: &str) -> bool {
    libs.iter().filter(|l| l.name == name).count() > 1
}

/// 为同名仓库生成能彼此区分的简短路径尾段；非同名库返回 `None`。
pub(crate) fn short_library_suffix(libs: &[QuietLibrary], lib: &QuietLibrary) -> Option<String> {
    if !has_duplicate_library_name(libs, &lib.name) || lib.path.is_empty() {
        return None;
    }
    let tail = |p: &str, depth: usize| -> String {
        let norm = p.replace('\\', "/");
        let parts: Vec<&str> = norm.split('/').filter(|s| !s.is_empty()).collect();
        let start = parts.len().saturating_sub(depth);
        parts[start..].join("/")
    };
    let peers: Vec<&QuietLibrary> = libs
        .iter()
        .filter(|other| other.name == lib.name && other.path != lib.path && !other.path.is_empty())
        .collect();
    for depth in 2..=4 {
        let candidate = tail(&lib.path, depth);
        if peers.iter().all(|other| tail(&other.path, depth) != candidate) {
            return Some(candidate);
        }
    }
    Some(lib.path.replace('\\', "/"))
}

/// 把 UI 层的 `<lib>/<sub...>` 文件夹路径折算为库内相对路径（库根返回空串）。
pub(crate) fn in_library_folder(lib_name: &str, selected_folder: &str) -> String {
    if selected_folder.is_empty() || selected_folder == lib_name {
        return String::new();
    }
    selected_folder
        .strip_prefix(&format!("{lib_name}/"))
        .unwrap_or(selected_folder)
        .to_string()
}

/// 解析导出/建目录的最终目标：`(library_root, cli_library, target_in)`。
/// 存在同名库时必须传 `cli_library = Some(root)` 并把 `target_in` 折算为库内相对路径，
/// 彻底避免 `quiet` CLI 因同名库报 `ambiguous`。
pub(crate) fn resolve_export_target(
    libs: &[QuietLibrary],
    selected_key: &str,
    selected_lib: &str,
    selected_folder: &str,
) -> (Option<PathBuf>, Option<PathBuf>, String) {
    let chosen = libs
        .iter()
        .find(|l| !selected_key.is_empty() && library_key(l) == selected_key)
        .or_else(|| libs.iter().find(|l| l.name == selected_lib));
    let library_root = chosen
        .map(|l| PathBuf::from(&l.path))
        .filter(|p| !p.as_os_str().is_empty());
    let duplicate = chosen.is_some_and(|l| has_duplicate_library_name(libs, &l.name));
    if duplicate && library_root.is_some() {
        let lib_name = chosen.map(|l| l.name.as_str()).unwrap_or(selected_lib);
        (
            library_root.clone(),
            library_root,
            in_library_folder(lib_name, selected_folder),
        )
    } else {
        (library_root, None, selected_folder.to_string())
    }
}

/// 只保留可用的库；优先按精确路径匹配偏好，其次兼容旧版按库名匹配。
pub(crate) fn pick_default_library_entry<'a>(
    libs: &'a [QuietLibrary],
    preferred: Option<&str>,
) -> Option<&'a QuietLibrary> {
    if let Some(pref) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(found) = libs.iter().find(|l| l.available && l.path == pref) {
            return Some(found);
        }
        if let Some(found) = libs.iter().find(|l| l.available && l.name == pref) {
            return Some(found);
        }
    }
    libs.iter().find(|l| l.available)
}

/// 只保留可用的库；不可用库仍渲染成禁用态，但不参与默认选择。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn pick_default_library(
    libs: &[QuietLibrary],
    preferred: Option<&str>,
) -> Option<String> {
    pick_default_library_entry(libs, preferred).map(|l| l.name.clone())
}

/// 切换库：同步 `selected_lib`，清空陈旧报错与旧目录树，把选中目标落到新库根。
///
/// `selected_lib` 必须一起切换，否则 `handle_quiet_folders` 会认为回包属于旧库而丢弃，
/// 目录列表将永远停在加载态。
pub(crate) fn begin_library_switch(
    error: &mut Option<String>,
    folders: &mut Vec<QuietFolder>,
    loading_folders: &mut bool,
    selected_lib: &mut String,
    selected_folder: &mut String,
    library: &str,
) {
    *error = None;
    folders.clear();
    *loading_folders = true;
    *selected_lib = library.to_string();
    *selected_folder = library.to_string();
}

/// 纯图条目：隐藏不适用的高亮开关与 `.xml` 兜底，避免必报错的入口。
pub(crate) fn selection_all_images(kinds: &[ItemKind]) -> bool {
    !kinds.is_empty() && kinds.iter().all(|k| *k == ItemKind::Image)
}

pub(crate) fn show_highlight_option(kinds: &[ItemKind]) -> bool {
    !selection_all_images(kinds)
}

/// 旧版 `.xml` 兜底只对「单篇文章」保留。
pub(crate) fn show_xml_fallback(ids_len: usize, kinds: &[ItemKind]) -> bool {
    ids_len == 1 && !selection_all_images(kinds)
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn count_kinds(kinds: &[ItemKind]) -> (usize, usize) {
    let articles = kinds.iter().filter(|k| **k == ItemKind::Article).count();
    (articles, kinds.len() - articles)
}

/// 批量导出的条目统计徽章文案。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn batch_summary(kinds: &[ItemKind]) -> String {
    let (articles, images) = count_kinds(kinds);
    let mut parts: Vec<String> = Vec::new();
    if articles > 0 {
        parts.push(crate::i18n::tf("{articles} 篇剪藏", &[("articles", format!("{}", articles))]));
    }
    if images > 0 {
        parts.push(crate::i18n::tf("{images} 张图片", &[("images", format!("{}", images))]));
    }
    if parts.is_empty() {
        return crate::i18n::t("已选 0 项").to_string();
    }
    crate::i18n::tf("已选 {}", &[("0", format!("{}", parts.join(" · ")))])
}

pub(crate) fn relative_folder<'a>(lib: &str, path: &'a str) -> &'a str {
    path.strip_prefix(&format!("{lib}/")).unwrap_or(path)
}

/// 库根目录行是否命中搜索词。
pub(crate) fn root_matches(lib: &str, query: &str) -> bool {
    let q = normalize_query(query);
    q.is_empty() || lib.to_lowercase().contains(&q)
}

/// 保持原顺序返回命中的文件夹下标（搜索为空时全量）。
pub(crate) fn filtered_folder_indices(
    folders: &[QuietFolder],
    lib: &str,
    query: &str,
) -> Vec<usize> {
    let q = normalize_query(query);
    let prefix = format!("{lib}/");
    folders
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            if q.is_empty() {
                return true;
            }
            let rel = f.path.strip_prefix(&prefix).unwrap_or(&f.path);
            f.path.to_lowercase().contains(&q)
                || f.title.to_lowercase().contains(&q)
                || rel.to_lowercase().contains(&q)
        })
        .map(|(i, _)| i)
        .collect()
}

// ---------- 同源小部件 ----------

fn quiet_button(
    p: &Palette,
    key: &str,
    label: &str,
    primary: bool,
    hover: f32,
) -> Stateful<Div> {
    text_button(
        p,
        key,
        if primary {
            TextButtonKind::Primary
        } else {
            TextButtonKind::Secondary
        },
        hover,
    )
    .cursor_pointer()
    .child(label.to_string())
}

/// 导出内容行右侧的弱化信息：来源域名 · 预计阅读时间（紧凑单行，均为真实字段）。
fn source_label(url: Option<&str>, kind: ItemKind, reading_min: u32) -> String {
    let host = url.and_then(source_host);
    let kind_label = if kind == ItemKind::Article {
        crate::i18n::t("文章")
    } else {
        crate::i18n::t("图片")
    };
    let minutes = reading_min > 0 && kind == ItemKind::Article;
    match (host, minutes) {
        (Some(host), true) => crate::i18n::tf(
            "{host} · 约 {reading_min} 分钟",
            &[
                ("host", format!("{}", host)),
                ("reading_min", format!("{}", reading_min)),
            ],
        ),
        (Some(host), false) => host,
        (None, true) => crate::i18n::tf(
            "约 {reading_min} 分钟",
            &[("reading_min", format!("{}", reading_min))],
        ),
        (None, false) => kind_label.to_string(),
    }
}

fn source_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split('/').next()?.trim();
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?.trim();
    (!host.is_empty() && host.contains('.')).then(|| host.to_string())
}

mod controller;
mod folder;
mod folder_tree;
mod relink;
mod targets;
mod options;
mod dialog;
mod obsidian;
mod obsidian_controller;
mod fields;
mod theme;
use theme::ExportStyle;
pub(crate) use obsidian::{ExportTarget, ObsidianExportState};

#[cfg(test)]
#[path = "../../../tests/unit/ui_export_modal_tests.rs"]
mod extra_tests;

/// 导出弹窗距视口顶部的固定锚点：切换目标/搜索目录/展开浮层时顶部与外框不上下跳变。
pub(crate) const EXPORT_MODAL_TOP_ANCHOR: f32 = 36.0;

pub(crate) fn export_modal_top_px(viewport_h: f32) -> f32 {
    EXPORT_MODAL_TOP_ANCHOR.min(((viewport_h - 340.0).max(32.0)) * 0.5)
}

/// 当前是否有输入框持有焦点（含 Quiet / Obsidian 弹出的内联新建子文件夹输入框）。
pub(crate) fn dialog_key_input_focused(
    title_focused: bool,
    search_focused: bool,
    obsidian_search_focused: bool,
    quiet_new_folder_open: bool,
    obsidian_new_folder_open: bool,
) -> bool {
    title_focused
        || search_focused
        || obsidian_search_focused
        || quiet_new_folder_open
        || obsidian_new_folder_open
}

/// 模态弹窗内禁止穿透到背后列表/阅读器的按键判定（无输入框聚焦时吞掉）。
pub(crate) fn should_swallow_key(key: &str, input_focused: bool) -> bool {
    if input_focused {
        return false;
    }
    matches!(
        key,
        "delete" | "backspace" | "space" | "enter" | "escape"
    )
}

/// 分层 Esc：内联新建 / 库下拉菜单 / 文件夹选择器 / 库选择菜单依次先收。
#[allow(clippy::too_many_arguments)]
pub(crate) fn esc_action_full(
    exporting: bool,
    new_folder_open: bool,
    lib_menu_open: bool,
    folder_picker_open: bool,
    vault_menu_open: bool,
) -> EscAction {
    if exporting {
        EscAction::Ignore
    } else if new_folder_open {
        EscAction::CancelNewFolder
    } else if folder_picker_open || lib_menu_open || vault_menu_open {
        EscAction::CloseLibMenu
    } else {
        EscAction::Close
    }
}


#[cfg(test)]
mod tests {
    // 父模块 `use gpui_kit::*` 会引入 gpui 的 `test` 宏，测试模块改用显式导入。
    use super::{
        batch_summary, begin_library_switch, can_close, count_kinds, enter_submits,
        esc_action, filtered_folder_indices, pick_default_library,
        relative_folder, root_matches, selection_all_images,
        show_highlight_option, show_xml_fallback, source_label, EscAction, QuietFolder,
        QuietLibrary,
    };
    use crate::api::ItemKind;

    fn lib(name: &str, available: bool) -> QuietLibrary {
        QuietLibrary {
            name: name.to_string(),
            path: format!("/tmp/{name}"),
            is_default: name == "main",
            available,
        }
    }

    #[test]
    fn default_library_skips_unavailable_and_falls_back_to_first_available() {
        let libs = vec![lib("gone", false), lib("main", false), lib("work", true)];
        // 上次记住的库已不可用：不能盲选它。
        assert_eq!(
            pick_default_library(&libs, Some("gone")).as_deref(),
            Some("work")
        );
        // 没有记住时取首个可用库。
        assert_eq!(pick_default_library(&libs, None).as_deref(), Some("work"));
        // 记住的库可用则优先。
        assert_eq!(
            pick_default_library(&libs, Some("work")).as_deref(),
            Some("work")
        );
        // 全部不可用：不返回任何目标，交给引导报错。
        let dead = vec![lib("gone", false), lib("main", false)];
        assert_eq!(pick_default_library(&dead, Some("main")), None);
        assert_eq!(pick_default_library(&[], Some("main")), None);
    }

    #[test]
    fn batch_summary_reports_articles_and_images() {
        assert_eq!(
            batch_summary(&[ItemKind::Article, ItemKind::Article, ItemKind::Image]),
            "已选 2 篇剪藏 · 1 张图片"
        );
        assert_eq!(batch_summary(&[ItemKind::Image]), "已选 1 张图片");
        assert_eq!(batch_summary(&[ItemKind::Article]), "已选 1 篇剪藏");
        assert_eq!(count_kinds(&[ItemKind::Article]), (1, 0));
        assert_eq!(count_kinds(&[ItemKind::Image, ItemKind::Image]), (0, 2));
    }

    #[test]
    fn image_only_selection_hides_highlights_and_xml_fallback() {
        let images = [ItemKind::Image, ItemKind::Image];
        let articles = [ItemKind::Article];
        let mixed = [ItemKind::Article, ItemKind::Image];

        assert!(selection_all_images(&images));
        assert!(!show_highlight_option(&images));
        assert!(!show_xml_fallback(1, &images));

        assert!(!selection_all_images(&articles));
        assert!(show_highlight_option(&articles));
        assert!(show_xml_fallback(1, &articles));
        assert!(!show_xml_fallback(3, &articles));

        assert!(!selection_all_images(&mixed));
        assert!(!show_xml_fallback(2, &mixed));
        // 空选区不算「纯图」，避免把入口全部藏掉。
        assert!(!selection_all_images(&[]));
    }

    #[test]
    fn exporting_blocks_all_close_paths() {
        assert!(!can_close(true));
        assert!(can_close(false));
        // X / 遮罩 / Esc 共用一个判定。
        assert_eq!(esc_action(true, false, false), EscAction::Ignore);
        assert_eq!(esc_action(true, true, true), EscAction::Ignore);
    }

    #[test]
    fn escape_closes_library_menu_before_dialog() {
        assert_eq!(esc_action(false, true, true), EscAction::CancelNewFolder);
        assert_eq!(esc_action(false, false, true), EscAction::CloseLibMenu);
        assert_eq!(esc_action(false, false, false), EscAction::Close);
    }

    #[test]
    fn source_label_stays_short_and_uses_real_fields() {
        assert_eq!(
            source_label(
                Some("https://example.com/a/b?q=1"),
                ItemKind::Article,
                6
            ),
            "example.com · 约 6 分钟"
        );
        // 带用户信息与端口的来源只保留域名。
        assert_eq!(
            source_label(Some("https://alice@example.com:8443/x"), ItemKind::Article, 0),
            "example.com"
        );
        // 本地相对路径不是域名：只显示类型。
        assert_eq!(
            source_label(Some("files/local/cover.jpg"), ItemKind::Image, 0),
            "图片"
        );
        // 图片来源域名同样只显示紧凑摘要（不展示类型字样）；无时长文章回退为「文章」。
        assert_eq!(
            source_label(Some("https://cdn.example.org/pic"), ItemKind::Image, 5),
            "cdn.example.org"
        );
        assert_eq!(source_label(Some("https://cdn.example.org/x"), ItemKind::Article, 0), "cdn.example.org");
        assert_eq!(source_label(None, ItemKind::Article, 0), "文章");
        assert_eq!(source_label(None, ItemKind::Image, 0), "图片");
    }

    #[test]
    fn library_switch_clears_stale_error_and_folder_tree() {
        let mut error = Some("旧的导出失败".to_string());
        let mut folders = vec![QuietFolder {
            path: "lib/work".into(),
            title: "work".into(),
            depth: 0,
        }];
        let mut loading = false;
        let mut selected_lib = "旧库".to_string();
        let mut selected = "旧库/other".to_string();
        begin_library_switch(
            &mut error,
            &mut folders,
            &mut loading,
            &mut selected_lib,
            &mut selected,
            "lib",
        );
        assert_eq!(error, None);
        assert!(folders.is_empty());
        assert!(loading);
        // selected_lib 必须同步，否则 handle_quiet_folders 会丢弃新库回包、列表永远转圈。
        assert_eq!(selected_lib, "lib");
        assert_eq!(selected, "lib");
    }

    #[test]
    fn enter_submits_only_with_cmd_when_an_input_is_focused() {
        // 搜索框/标题框聚焦：裸 Enter 交给输入框（输入法选词、换行），Cmd/Ctrl+Enter 才提交。
        assert!(!enter_submits(false, true, false, false));
        assert!(enter_submits(true, true, false, false));
        // 无输入框聚焦：裸 Enter 直接导出。
        assert!(enter_submits(false, false, false, false));
        assert!(enter_submits(true, false, false, false));
        // 导出中 / 内联新建目录未收口：任何组合都不提交。
        assert!(!enter_submits(true, false, true, false));
        assert!(!enter_submits(true, false, false, true));
    }

    #[test]
    fn folder_filter_detects_empty_state() {
        let folders = vec![
            QuietFolder {
                path: "lib/work/reading".into(),
                title: "reading".into(),
                depth: 1,
            },
            QuietFolder {
                path: "lib/work/Archive".into(),
                title: "Archive".into(),
                depth: 1,
            },
        ];
        // 空搜索：全量，且库根可见。
        assert_eq!(filtered_folder_indices(&folders, "lib", "  ").len(), 2);
        assert!(root_matches("lib", ""));
        // 大小写不敏感、命中相对路径。
        assert_eq!(
            filtered_folder_indices(&folders, "lib", " READ ").len(),
            1
        );
        // 无匹配：不返回行 → 渲染空态 + 一键清空筛选。
        let none = filtered_folder_indices(&folders, "lib", "zzz");
        assert!(none.is_empty());
        assert!(!root_matches("lib", "zzz"));
        assert_eq!(relative_folder("lib", "lib/work/reading"), "work/reading");
    }
}
