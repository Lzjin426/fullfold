//! 仅开发/测试特性编译的轻量自动化接口。
//!
//! 通过 `FULLFOLD_DEVTOOLS` 环境变量驱动空间、主题、筛选、打开文章/预览/菜单，
//! 并可把当前状态写到 `FULLFOLD_DEVTOOLS_STATE` 指定文件，供截图/回归脚本核验。
//! 默认构建不启用 `devtools` feature，本模块完全不编入二进制。
//!
//! 规格格式为 `key=value;key=value`，未知键与空值一律忽略：
//! - `space=clips|gallery`、`theme=light|dark|system`：启动首帧生效；
//! - `open=first|<id|标题片段>`：打开文章或选中条目；
//! - `theme_toggle=1`：列表就绪后切换深浅色；
//! - `inspector=open|closed|toggle`：检查器显隐；
//! - `overlay=quicklook|detail`：图库空格快看 / 内嵌详情；
//! - `menu=item|folder|tag`：右键菜单；
//! - `popup=more|filter|import`：小弹窗（`popup_anchor=left` 可改锚点）；
//! - `state=<路径>` / `FULLFOLD_DEVTOOLS_STATE`：状态文件；
//! - `state_delay_ms=<毫秒>`：settled 状态延迟，默认 1500。
//!
//! 状态文件先写一份 `phase="applied"`，延迟后再写 `phase="settled"`：
//! 截图脚本只认后者，避免正文/列表异步刷新尚未完成时误判。
//!
//! 真实交互 E2E 额外能力（`--profile real`，见 `scripts/smoke_gui.py`）：
//! - 状态文件扩展 `counts` / `folders` / `reader_view` / `snapshot_state` /
//!   `scale_factor` / `viewport` / `search` / `search_open` / `welcome_open` /
//!   `welcome_can_cancel` / `always_on_top` / `rects`（逻辑 px 的 `inspector_toggle`、
//!   `inspector_panel`、`sidebar_inbox_row`、`sidebar_title`、
//!   `sidebar_add_btn`、`toolbar_pin`、`reader_header`、`reader_pane`、`reader_seg`、`clip_card_first`、
//!   `drag_ghost`）；
//! - 任意状态变化后 80ms 节流重写 `phase="live"`，供 Python 轮询点击后的最新状态；
//! - `FULLFOLD_DEVTOOLS_CMD` 指定命令文件，脚本写 `seq=<递增>;move=first:<文件夹>`
//!   （走真实 `add_items_to_folder` 路径）/ `next=<次数>` / `view=snapshot|clean` /
//!   `welcome=switch|close` / `theme=light|dark|system` /
//!   `panel_query=<词>` / `panel_scope=all|images|clips` / `panel_clear=1` /
//!   `anno=open|close|toggle` / `focus=toggle` / `notice=dismiss` /
//!   `preview=quicklook|detail|close` /
//!   `zoom=in|out|reset|double|fit` / `wheel=<dy>[:zoom]` / `pinch=<delta>`
//!   （缩放类命令作用于当前打开的预览层），
//!   应用每 150ms 轮询执行一次更大的 `seq`。
//!
//! 示例：
//! `FULLFOLD_DEVTOOLS="space=gallery;open=first;overlay=quicklook;state=<temp>/fullfold-state.json"`

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::*;

use crate::api::ItemKind;
use crate::{AppSpace, AppView, ContextMenu, ContextMenuKind, PopupKind, PreviewMode, ThemePref};

/// 逻辑像素矩形探针槽：`[x, y, w, h]`，未测量为 `None`。
pub(crate) type RectSlot = Rc<Cell<Option<[f32; 4]>>>;

/// 当前 E2E 需要量化的界面矩形；由各处 canvas prepaint 探针实时回填。
#[derive(Clone, Default)]
pub(crate) struct RectSlots {
    pub inspector_toggle: RectSlot,
    pub inspector_panel: RectSlot,
    pub sidebar_inbox_row: RectSlot,
    /// 侧栏第一个文件夹 / 标签行；搜索 P1 真机点击证据用。
    pub sidebar_folder_first: RectSlot,
    pub sidebar_tag_first: RectSlot,
    /// 条件条上唯一的「清除筛选」。
    pub chip_clear_all: RectSlot,
    /// 顶栏全局搜索入口；悬停气泡层级截图与真机悬停证据用。
    pub toolbar_search: RectSlot,
    /// 图库 / 剪藏顶栏的小图钉按钮；真机点击切换窗口置顶用。
    pub toolbar_pin: RectSlot,
    /// 侧栏左上角图库名称文字节点；长库名应在此节点内省略截断。
    pub sidebar_title: RectSlot,
    /// 侧栏左上角 `+` 导入按钮；与标题之间必须保持间距、绝不重叠。
    pub sidebar_add_btn: RectSlot,
    pub reader_header: RectSlot,
    pub reader_pane: RectSlot,
    /// 阅读器「纯净 / 快照」分段槽（含内边距）；共享滑块逐帧取证用。
    pub reader_seg: RectSlot,
    /// 设置弹窗四处分段槽（主题/默认空间/行距/版心宽度）；共享滑块取证用。
    pub settings_theme_seg: RectSlot,
    pub settings_space_seg: RectSlot,
    pub settings_lh_seg: RectSlot,
    pub settings_rw_seg: RectSlot,
    /// 信息栏内的封面预览块；文章无封面时不渲染，槽位保持 None。
    pub inspector_preview: RectSlot,
    /// 图库专属色板区块；剪藏文章不渲染，槽位保持 None。
    pub inspector_palette: RectSlot,

    /// 阅读区浮动目录面板整体。
    pub toc_panel: RectSlot,
    /// 左缘刻度条（收起态）。
    pub toc_rail: RectSlot,
    /// 阅读区正文列的内容盒宽度（标题区同宽，用于核验可读下限）。
    pub reader_article_col: RectSlot,
    /// 右侧划词标注抽屉整体（开合、宽度恒定与并排/浮层取证）。
    pub reader_anno_drawer: RectSlot,
    /// 浮动目录第一条标题行（用于真实点击跳转）。
    pub toc_first_item: RectSlot,
    /// 图库第一张卡片（用于真实拖拽框选）。
    pub gallery_tile_first: RectSlot,
    /// Quiet 图库第一张图片卡片；E2E 点开灯箱用。
    pub quiet_card_first: RectSlot,
    /// Quiet 图库右键菜单「收件箱」行与第一个文件夹行；E2E 真点导入用。
    pub quiet_import_inbox_row: RectSlot,
    pub quiet_import_folder_first: RectSlot,
    /// 侧栏「文件夹 +」按钮、「新建文件夹 / 导入 Quiet 仓库…」两行：E2E 真点走导入流程。
    pub sidebar_folder_add: RectSlot,
    pub folder_add_new: RectSlot,
    pub folder_add_quiet: RectSlot,
    /// Quiet 仓库选择器外壳与第一个库行；E2E 真点选库导入。
    pub quiet_repo_picker: RectSlot,
    pub quiet_repo_picker_first: RectSlot,
    /// 侧栏第一个 Quiet 仓库条目；E2E 右键「移除此仓库」用。
    pub sidebar_quiet_repo_first: RectSlot,
    /// Quiet 仓库右键菜单「移除此仓库」行。
    pub quiet_repo_remove_item: RectSlot,

    /// Quiet 视图底部浮岛：三种视图模式与密度缩放按钮；E2E 真点验证布局生效。
    pub dock_view_waterfall: RectSlot,
    pub dock_view_rows: RectSlot,
    pub dock_view_list: RectSlot,
    pub dock_zoom_out: RectSlot,
    pub dock_zoom_in: RectSlot,
    /// Quiet 灯箱上一张/下一张与信息栏开关按钮。
    pub quiet_prev: RectSlot,
    pub quiet_next: RectSlot,
    pub quiet_info: RectSlot,

    /// 剪藏列表第一张卡片（用于真实拖拽幽灵取证）。
    pub clip_card_first: RectSlot,

    /// 「导出到 Quiet」弹窗外壳与关键控件：供真实点击 E2E 使用。
    pub quiet_dialog: RectSlot,
    pub quiet_lib_select: RectSlot,
    pub quiet_search: RectSlot,
    pub quiet_new_folder: RectSlot,
    pub quiet_folder_list: RectSlot,
    pub quiet_opt_hl: RectSlot,
    pub quiet_opt_open: RectSlot,
    pub quiet_submit: RectSlot,
    pub quiet_cancel: RectSlot,
    pub quiet_xml: RectSlot,
    pub quiet_close: RectSlot,

    /// 通知卡的「动作」与关闭按钮（真实点击 E2E）。探针跟随当前最上面一张
    /// 卡片、与 key 无关；卡片全部关闭后槽位清空，状态文件读回 `null`。
    pub notice_action: RectSlot,
    pub notice_close: RectSlot,
}

/// devtools 运行时枢纽：状态文件、命令文件、矩形探针与节流写盘状态。
pub(crate) struct DevHub {
    pub state_path: Option<PathBuf>,
    pub cmd_path: Option<PathBuf>,
    pub rects: RectSlots,
    pub action_error: Option<String>,
    last_seq: u64,
    write_scheduled: bool,
    write_wanted: bool,
}

impl Default for DevHub {
    fn default() -> Self {
        Self {
            state_path: None,
            cmd_path: None,
            rects: RectSlots::default(),
            action_error: None,
            last_seq: 0,
            write_scheduled: false,
            write_wanted: false,
        }
    }
}

/// 不可见矩形探针：铺满父元素，在 prepaint 时把逻辑像素 bounds 写入共享槽。
///
/// 只接收坐标，不绘制、不拦截输入；父元素需要 `.relative()` 才能让绝对定位
/// 落在自身内容盒上（仓库内快照宿主也是同一套 canvas 探针模式）。
pub(crate) fn rect_probe(slot: RectSlot) -> impl IntoElement {
    canvas(
        move |bounds, _window, _cx| {
            let next = [
                bounds.origin.x.as_f32(),
                bounds.origin.y.as_f32(),
                bounds.size.width.as_f32(),
                bounds.size.height.as_f32(),
            ];
            if slot.get() != Some(next) {
                slot.set(Some(next));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

fn rect_json(slot: &RectSlot) -> serde_json::Value {
    match slot.get() {
        Some([x, y, w, h]) => serde_json::json!([x, y, w, h]),
        None => serde_json::Value::Null,
    }
}

/// 内容盒宽度探针：作为普通流内 0 高子元素，量到的是父元素去掉内边距后的宽度
/// （rect_probe 走绝对定位、量到的是含内边距的整盒，不能用于正文列宽）。
pub(crate) fn content_width_probe(slot: RectSlot) -> impl IntoElement {
    canvas(
        move |bounds, _window, _cx| {
            let next = [
                bounds.origin.x.as_f32(),
                bounds.origin.y.as_f32(),
                bounds.size.width.as_f32(),
                bounds.size.height.as_f32(),
            ];
            if slot.get() != Some(next) {
                slot.set(Some(next));
            }
        },
        |_, _, _, _| {},
    )
    .w_full()
    .h(px(0.))
}

thread_local! {
    /// 拖拽预览是独立于根元素树的浮层，无法从 AppView 树内探针取到；
    /// 由幽灵视图自身 prepaint 回填窗口坐标，供 E2E 核验「幽灵跟手」。
    static DRAG_GHOST: RectSlot = Rc::new(Cell::new(None));
}

pub(crate) fn drag_ghost_slot() -> RectSlot {
    DRAG_GHOST.with(Rc::clone)
}

pub(crate) fn drag_ghost_probe() -> impl IntoElement {
    rect_probe(drag_ghost_slot())
}

/// 状态文件在真实交互后节流重写：80ms 内的连续变化合并为一次落盘，
/// 保证 Python 在真实鼠标点击/移动文件夹后能立刻轮询到最新状态。
pub(crate) fn touch_state(app: &mut AppView, cx: &mut Context<AppView>) {
    if app.devtools_hub.state_path.is_none() {
        return;
    }
    app.devtools_hub.write_wanted = true;
    if app.devtools_hub.write_scheduled {
        return;
    }
    app.devtools_hub.write_scheduled = true;
    let task = cx.spawn(async move |this, cx| {
        cx.background_executor()
            .timer(Duration::from_millis(80))
            .await;
        let _ = this.update(cx, |app, _| {
            app.devtools_hub.write_scheduled = false;
            if !app.devtools_hub.write_wanted {
                return;
            }
            app.devtools_hub.write_wanted = false;
            if let Some(path) = app.devtools_hub.state_path.clone() {
                write_state_at(&path, app, "live", "");
            }
        });
    });
    task.detach();
}

/// 解析 `key=value;key=value`，忽略空项与未知键。
pub(crate) fn parse(spec: &str) -> Vec<(String, String)> {
    spec.split([';', ','])
        .filter_map(|part| {
            let (key, value) = part.split_once('=')?;
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim();
            (!key.is_empty() && !value.is_empty()).then(|| (key, value.to_string()))
        })
        .collect()
}

fn value(spec: &str, key: &str) -> Option<String> {
    parse(spec)
        .into_iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
}

fn truthy(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// 启动阶段读取（space / theme），在窗口创建时就决定首帧布局。
pub(crate) fn startup_value(key: &str) -> Option<String> {
    let spec = std::env::var("FULLFOLD_DEVTOOLS").ok()?;
    value(&spec, key)
}

fn open_target(app: &AppView, target: &str) -> Option<usize> {
    if target.eq_ignore_ascii_case("first") {
        return (!app.collection.items.is_empty()).then_some(0);
    }
    app.collection.items
        .iter()
        .position(|item| item.id == target || item.title.contains(target))
}

/// 第一条可全屏预览的素材（图片）；文章不能进快看或内嵌详情。
fn preview_target(app: &AppView) -> Option<usize> {
    app.collection.items.iter().position(|item| item.kind == ItemKind::Image)
}

fn popup_kind(name: &str) -> Option<PopupKind> {
    match name.to_ascii_lowercase().as_str() {
        "share" | "export" | "reader_share" | "more" | "reader_more" => {
            Some(PopupKind::ReaderMore)
        }
        "filter" | "filters" => Some(PopupKind::Filter),
        "import" | "import_menu" => Some(PopupKind::ImportMenu),
        _ => None,
    }
}

fn popup_name(kind: PopupKind) -> &'static str {
    match kind {
        PopupKind::Filter => "filter",
        PopupKind::ImportMenu => "import",
        PopupKind::ReaderMore => "more",
    }
}

/// 设置页签名称（截图与 E2E 用）。
fn settings_tab(name: &str) -> Option<crate::ui::settings_modal::SettingsTab> {
    use crate::ui::settings_modal::SettingsTab;
    match name.to_ascii_lowercase().as_str() {
        "extension" | "ext" | "browser" | "browsers" => Some(SettingsTab::Extension),
        "general" | "appearance" => Some(SettingsTab::General),
        "reader" | "reading" => Some(SettingsTab::Reader),
        "connections" | "conn" | "quiet" => Some(SettingsTab::Connections),
        "advanced" | "adv" => Some(SettingsTab::Advanced),
        "storage" | "data" => Some(SettingsTab::Storage),
        _ => None,
    }
}

fn settings_tab_name(tab: crate::ui::settings_modal::SettingsTab) -> &'static str {
    use crate::ui::settings_modal::SettingsTab;
    match tab {
        SettingsTab::Extension => "extension",
        SettingsTab::General => "general",
        SettingsTab::Reader => "reader",
        SettingsTab::Storage => "storage",
        SettingsTab::Connections => "connections",
        SettingsTab::Advanced => "advanced",
    }
}

/// 列表就绪后按顺序执行筛选 / 打开 / 主题 / 检查器 / 预览 / 菜单 / 弹窗；只执行一次。
pub(crate) fn apply_after_list(
    app: &mut AppView,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::Context<AppView>,
) {
    let Ok(spec) = std::env::var("FULLFOLD_DEVTOOLS") else {
        return;
    };
    static APPLIED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if APPLIED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }

    let mut opened = String::new();
    // 截图证据：启动后切到指定导航（回收站横幅等外围界面）。
    if let Some(nav) = value(&spec, "nav") {
        let target = match nav.to_ascii_lowercase().as_str() {
            "all" | "全部" => Some(crate::NavSel::All),
            "inbox" | "收件箱" => Some(crate::NavSel::Inbox),
            "archived" | "archive" | "归档" => Some(crate::NavSel::Archived),
            "trash" | "回收站" => Some(crate::NavSel::Trash),
            // Quiet 仓库是用户导入的多个来源：导航值写 `quiet-gallery` 或仓库名。
            "quiet-gallery" | "quiet_gallery" | "quiet" | "quiet-repo" => app
                .quiet.repos
                .first()
                .map(|repo| crate::NavSel::QuietRepo(repo.id.clone())),
            other => app
                .quiet.repos
                .iter()
                .find(|repo| repo.name.to_ascii_lowercase() == other)
                .map(|repo| crate::NavSel::QuietRepo(repo.id.clone())),
        };
        if let Some(nav) = target {
            app.set_nav(nav, window, cx);
        }
    }
    // 侧栏标签 / 文件夹点击同路径：直接调 `set_nav`，验证它归一为条件芯片。
    if let Some(tag) = value(&spec, "nav_tag") {
        app.set_nav(crate::NavSel::Tag(tag), window, cx);
    }
    if let Some(name) = value(&spec, "nav_folder") {
        if let Some(folder) = app
            .collection.folders
            .iter()
            .find(|f| f.name == name || f.id == name)
            .cloned()
        {
            app.set_nav(crate::NavSel::Folder(folder.id), window, cx);
        }
    }
    if let Some(target) = value(&spec, "open") {
        if let Some(ix) = open_target(app, &target) {
            let item = app.collection.items[ix].clone();
            opened = item.id.clone();
            if app.space == AppSpace::Clips {
                app.collection.selection = vec![item.id.clone()];
                app.collection.anchor_ix = Some(ix);
                app.load_selection();
                app.open_clip_in_pane(item.id, cx);
            } else {
                app.select_index(ix, false, cx);
            }
        }
    }

    // 搜索 P1 截图证据：就地搜索词 / 条件芯片 / Ctrl+K 面板。
    if let Some(text) = value(&spec, "search") {
        app.apply_inplace_search_text(&text, window, cx);
        app.navigation.search_open = value(&spec, "search_open").as_deref().map(truthy) != Some(false);
        app.request_query(true);
        cx.notify();
    }
    if value(&spec, "search_open").as_deref().map(truthy) == Some(true) {
        app.navigation.search_open = true;
        cx.notify();
    }
    if let Some(tag) = value(&spec, "chip_tag") {
        // spec 解析器本身按逗号切分，这里用 `|` 分隔多枚标签。
        for name in tag.split('|').map(str::trim).filter(|t| !t.is_empty()) {
            app.navigation.conds.toggle_tag(name);
        }
        app.request_query(true);
        cx.notify();
    }
    if let Some(folder) = value(&spec, "chip_folder") {
        if let Some(f) = app
            .collection.folders
            .iter()
            .find(|f| f.name == folder || f.id == folder)
            .cloned()
        {
            app.navigation.conds.toggle_folder(&f.id);
            app.request_query(true);
            cx.notify();
        }
    }
    if let Some(hex) = value(&spec, "chip_color") {
        app.navigation.conds.toggle_color(&hex);
        app.request_query(true);
        cx.notify();
    }
    if let Some(ext) = value(&spec, "chip_ext") {
        app.navigation.conds.toggle_ext(&ext);
        app.request_query(true);
        cx.notify();
    }
    if value(&spec, "chip_uncategorized").as_deref().map(truthy) == Some(true) {
        app.navigation.conds.uncategorized = true;
        app.request_query(true);
        cx.notify();
    }
    if value(&spec, "chip_untagged").as_deref().map(truthy) == Some(true) {
        app.navigation.conds.untagged = true;
        app.request_query(true);
        cx.notify();
    }
    if let Some(panel) = value(&spec, "panel") {
        if matches!(panel.to_ascii_lowercase().as_str(), "open" | "1" | "true") {
            app.open_search_panel(window, cx);
            if let Some(q) = value(&spec, "panel_query") {
                app.search_panel_set_query(&q, window, cx);
            }
            if let Some(scope) = value(&spec, "panel_scope") {
                let scope = match scope.to_ascii_lowercase().as_str() {
                    "images" | "image" | "图" => crate::ui::search_panel::PanelScope::Images,
                    "clips" | "clip" | "集" => crate::ui::search_panel::PanelScope::Clips,
                    _ => crate::ui::search_panel::PanelScope::All,
                };
                app.set_search_panel_scope(scope, window, cx);
            }
            if let Some(n) = value(&spec, "panel_select").and_then(|v| v.parse::<i32>().ok()) {
                for _ in 0..n.max(0) {
                    app.move_search_panel_selection(1, cx);
                }
            }
            if value(&spec, "panel_enter").as_deref().map(truthy) == Some(true) {
                app.activate_search_panel(window, cx);
            }
            cx.notify();
        }
    }

    if value(&spec, "theme_toggle").as_deref().map(truthy) == Some(true) {
        let next = match app.theme_pref {
            ThemePref::Dark => ThemePref::Light,
            _ => ThemePref::Dark,
        };
        app.set_theme_pref(next, cx);
    }

    if let Some(inspector) = value(&spec, "inspector") {
        match inspector.to_ascii_lowercase().as_str() {
            "open" | "show" | "shown" => app.set_inspector_open(true),
            "closed" | "close" | "hide" | "hidden" => app.set_inspector_open(false),
            "toggle" => app.toggle_inspector(),
            _ => {}
        }
        cx.notify();
    }

    // 仅自动化：直接展开信息栏的「EXIF 拍摄参数」折叠区（截图证据用）。
    if value(&spec, "exif").as_deref().map(truthy) == Some(true) {
        app.interaction.exif_open = true;
        cx.notify();
    }

    if let Some(mode) = value(&spec, "overlay") {
        if app.space == AppSpace::Gallery {
            if let Some(ix) = preview_target(app) {
                match mode.to_ascii_lowercase().as_str() {
                    "quicklook" | "quick" | "space" => {
                        app.open_preview_with_window(ix, window);
                        app.select_index(ix, false, cx);
                    }
                    "detail" | "inline" => app.open_detail(ix, cx),
                    _ => {}
                }
                cx.notify();
            }
        }
    }

    if let Some(menu) = value(&spec, "menu") {
        // 位置取视口左上方，右键菜单自身会按四边安全区收进窗口。
        let x = if app.viewport_w > 0.0 {
            app.viewport_w * 0.36
        } else {
            360.0
        };
        let y = if app.viewport_h > 0.0 {
            app.viewport_h * 0.30
        } else {
            220.0
        };
        let pos = point(px(x), px(y));
        match menu.to_ascii_lowercase().as_str() {
            "item" => {
                if !app.collection.items.is_empty() {
                    app.on_tile_right_click(0, pos, window, cx);
                }
            }
            "folder" => {
                let folder = app
                    .collection.folders
                    .first()
                    .map(|f| (f.id.clone(), f.name.clone()));
                if let Some((id, name)) = folder {
                    app.navigation.context_menu = Some(ContextMenu {
                        kind: ContextMenuKind::Folder { id, name },
                        pos,
                    });
                    cx.notify();
                }
            }
            "tag" => {
                let tag = app.collection.tags.first().map(|t| t.name.clone());
                if let Some(name) = tag {
                    app.navigation.context_menu = Some(ContextMenu {
                        kind: ContextMenuKind::Tag(name),
                        pos,
                    });
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    if let Some(popup) = value(&spec, "popup") {
        if let Some(kind) = popup_kind(&popup) {
            let anchor_left = value(&spec, "popup_anchor")
                .as_deref()
                .map(|v| v.eq_ignore_ascii_case("left"))
                .unwrap_or(false);
            app.open_popup(kind, anchor_left);
            cx.notify();
        }
    }

    // 筛选浮层主色调色板：截图证据需要展开态 + 自定义色。
    if value(&spec, "picker").as_deref().map(truthy) == Some(true)
        && app.navigation.popup == Some(PopupKind::Filter)
    {
        app.open_filter_picker_for_shot(window, cx);
        if let Some(hex) = value(&spec, "picker_color") {
            app.set_filter_picker_hex_for_shot(&hex, window, cx);
        }
        if value(&spec, "picker_focus").as_deref().map(truthy) == Some(true) {
            app.focus_filter_hex_for_shot(window, cx);
        }
        cx.notify();
    }

    // 设置弹窗：直接打开指定页签（多浏览器插件列表等截图证据）。
    if let Some(tab) = value(&spec, "settings").and_then(|name| settings_tab(&name)) {
        app.open_settings(tab, cx);
        cx.notify();
    }

    // 统一弹窗截图证据：`dialog=newfolder|newtag|rename|deletefolder|purge|emptytrash`。
    if let Some(kind) = value(&spec, "dialog") {
        match kind.to_ascii_lowercase().as_str() {
            "newfolder" | "new-folder" => {
                app.open_new_folder_dialog(None, None, window, cx);
            }
            "newtag" | "new-tag" => app.open_new_tag_dialog(window, cx),
            "rename" => {
                if let Some(folder) = app.collection.folders.first() {
                    app.open_rename_folder_dialog(
                        folder.id.clone(),
                        folder.name.clone(),
                        window,
                        cx,
                    );
                }
            }
            "deletefolder" | "delete-folder" => {
                if let Some(folder) = app.collection.folders.first() {
                    app.open_confirm_delete_folder_dialog(
                        folder.id.clone(),
                        folder.name.clone(),
                        cx,
                    );
                }
            }
            "purge" => {
                if let Some(id) = app
                    .collection.selection
                    .first()
                    .cloned()
                    .or_else(|| app.collection.items.first().map(|item| item.id.clone()))
                {
                    app.open_confirm_purge_dialog(vec![id], cx);
                }
            }
            "emptytrash" | "empty-trash" => app.open_confirm_empty_trash_dialog(cx),
            _ => {}
        }
        cx.notify();
    }

    // 真窗口 E2E：启动后直接打开「导出到 Quiet」，后续全部走真实鼠标/键盘路径。
    if let Some(mode) = value(&spec, "quiet") {
        if matches!(
            mode.to_ascii_lowercase().as_str(),
            "open" | "1" | "true" | "first"
        ) {
            let id = app
                .collection.selection
                .first()
                .cloned()
                .or_else(|| app.collection.items.first().map(|item| item.id.clone()));
            if let Some(id) = id {
                app.open_quiet_export_dialog(vec![id], window, cx);
                cx.notify();
            }
        }
    }

    let state = value(&spec, "state").or_else(|| {
        std::env::var("FULLFOLD_DEVTOOLS_STATE")
            .ok()
            .filter(|v| !v.trim().is_empty())
    });
    let cmd = std::env::var("FULLFOLD_DEVTOOLS_CMD")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from);
    app.devtools_hub.cmd_path = cmd.clone();
    if let Some(state) = state {
        let path = PathBuf::from(state);
        app.devtools_hub.state_path = Some(path.clone());
        write_state_at(&path, app, "applied", &opened);
        let delay = value(&spec, "state_delay_ms")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(1500);
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay))
                .await;
            let _ = this.update(cx, |app, _| {
                // settled 只在启动阶段写一次；真实交互后的状态由 touch_state 节流续写。
                write_state_at(&path, app, "settled", &opened);
            });
        });
        task.detach();
    }
    if cmd.is_some() {
        start_command_watch(window, cx);
    }
}

/// 轮询 `FULLFOLD_DEVTOOLS_CMD` 指定的命令文件，供 Python 在真实点击后驱动动作。
///
/// 协议：`seq=<递增整数>;move=first:<文件夹名>` / `next=<次数>` / `view=snapshot|clean` /
/// `find=<查询词>`（打开页内查找并填入词，供截图核验命中高亮）/ `space=gallery|clips` /
/// `chip_color=<#RRGGBB>` / `chip_clear` / `inspector=open|close|toggle` / `open=<ID|标题>` /
/// `window=<宽>x<高>`（窄窗巡检）。
/// 只执行比上次更大的 `seq`，天然幂等；每次执行后立即触达状态重写。
fn start_command_watch(window: &mut Window, cx: &mut Context<AppView>) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let task = cx.spawn_in(window, async move |this, cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let path = match this.update(cx, |app, _| app.devtools_hub.cmd_path.clone()) {
                Ok(Some(path)) => path,
                _ => break,
            };
            let Ok(raw) = std::fs::read_to_string(&path) else {
                continue;
            };
            let pairs = parse(&raw);
            let seq = pairs
                .iter()
                .find(|(k, _)| k == "seq")
                .and_then(|(_, v)| v.trim().parse::<u64>().ok())
                .unwrap_or(0);
            if seq == 0 {
                continue;
            }
            let fresh = this
                .update(cx, |app, _| {
                    if seq <= app.devtools_hub.last_seq {
                        false
                    } else {
                        app.devtools_hub.last_seq = seq;
                        true
                    }
                })
                .unwrap_or(false);
            if !fresh {
                continue;
            }
            let _ = this.update_in(cx, |app, window, cx| {
                apply_command(app, &pairs, window, cx);
                touch_state(app, cx);
            });
        }
    });
    task.detach();
}

/// 执行一条命令文件指令；动作全部走真实界面路径（与用户点击同一条链路）。
mod commands;
mod state;
use commands::apply_command;
use state::{first_quiet_image, write_state_at};
pub(crate) use state::{startup_space, startup_theme};

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn parses_semicolon_and_comma_specs() {
        let parsed = super::parse("space=clips; theme=dark,open=first;empty=;=x");
        assert_eq!(
            parsed,
            vec![
                ("space".into(), "clips".into()),
                ("theme".into(), "dark".into()),
                ("open".into(), "first".into()),
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn maps_popup_and_truthy_names() {
        assert_eq!(super::popup_name(crate::PopupKind::ReaderMore), "more");
        assert!(super::truthy("1"));
        assert!(super::truthy("TRUE"));
        assert!(!super::truthy("0"));
        assert!(!super::truthy("off"));
    }
}
