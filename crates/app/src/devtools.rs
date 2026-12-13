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
//! - `popup=more|share|filter|import`：小弹窗（`popup_anchor=left` 可改锚点）；
//! - `state=<路径>` / `FULLFOLD_DEVTOOLS_STATE`：状态文件；
//! - `state_delay_ms=<毫秒>`：settled 状态延迟，默认 1500。
//!
//! 状态文件先写一份 `phase="applied"`，延迟后再写 `phase="settled"`：
//! 截图脚本只认后者，避免正文/列表异步刷新尚未完成时误判。
//!
//! 真实交互 E2E 额外能力（`--profile real`，见 `scripts/smoke_gui.py`）：
//! - 状态文件扩展 `counts` / `folders` / `reader_view` / `snapshot_state` /
//!   `scale_factor` / `viewport` / `search` / `search_open` / `welcome_open` /
//!   `welcome_can_cancel` / `rects`（逻辑 px 的 `inspector_toggle`、
//!   `inspector_panel`、`sidebar_inbox_row`、`sidebar_title`、
//!   `sidebar_add_btn`、`reader_header`、`reader_pane`、`reader_seg`、`clip_card_first`、
//!   `drag_ghost`）；
//! - 任意状态变化后 80ms 节流重写 `phase="live"`，供 Python 轮询点击后的最新状态；
//! - `FULLFOLD_DEVTOOLS_CMD` 指定命令文件，脚本写 `seq=<递增>;move=first:<文件夹>`
//!   （走真实 `add_items_to_folder` 路径）/ `next=<次数>` / `view=snapshot|clean` /
//!   `welcome=switch|close` / `theme=light|dark|system` /
//!   `anno=open|close|toggle` / `focus=toggle` / `notice=dismiss`，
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
        return (!app.items.is_empty()).then_some(0);
    }
    app.items
        .iter()
        .position(|item| item.id == target || item.title.contains(target))
}

/// 第一条可全屏预览的素材（图片）；文章不能进快看或内嵌详情。
fn preview_target(app: &AppView) -> Option<usize> {
    app.items.iter().position(|item| item.kind == ItemKind::Image)
}

fn popup_kind(name: &str) -> Option<PopupKind> {
    match name.to_ascii_lowercase().as_str() {
        "more" | "reader_more" => Some(PopupKind::ReaderMore),
        "share" | "export" | "reader_share" => Some(PopupKind::ReaderShare),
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
        PopupKind::ReaderShare => "share",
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
        _ => None,
    }
}

fn settings_tab_name(tab: crate::ui::settings_modal::SettingsTab) -> &'static str {
    use crate::ui::settings_modal::SettingsTab;
    match tab {
        SettingsTab::Extension => "extension",
        SettingsTab::General => "general",
        SettingsTab::Reader => "reader",
        SettingsTab::Connections => "connections",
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
                .quiet_repos
                .first()
                .map(|repo| crate::NavSel::QuietRepo(repo.id.clone())),
            other => app
                .quiet_repos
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
            .folders
            .iter()
            .find(|f| f.name == name || f.id == name)
            .cloned()
        {
            app.set_nav(crate::NavSel::Folder(folder.id), window, cx);
        }
    }
    if let Some(target) = value(&spec, "open") {
        if let Some(ix) = open_target(app, &target) {
            let item = app.items[ix].clone();
            opened = item.id.clone();
            if app.space == AppSpace::Clips {
                app.selection = vec![item.id.clone()];
                app.anchor_ix = Some(ix);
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
        app.search_open = value(&spec, "search_open").as_deref().map(truthy) != Some(false);
        app.request_query(true);
        cx.notify();
    }
    if value(&spec, "search_open").as_deref().map(truthy) == Some(true) {
        app.search_open = true;
        cx.notify();
    }
    if let Some(tag) = value(&spec, "chip_tag") {
        // spec 解析器本身按逗号切分，这里用 `|` 分隔多枚标签。
        for name in tag.split('|').map(str::trim).filter(|t| !t.is_empty()) {
            app.conds.toggle_tag(name);
        }
        app.request_query(true);
        cx.notify();
    }
    if let Some(folder) = value(&spec, "chip_folder") {
        if let Some(f) = app
            .folders
            .iter()
            .find(|f| f.name == folder || f.id == folder)
            .cloned()
        {
            app.conds.toggle_folder(&f.id);
            app.request_query(true);
            cx.notify();
        }
    }
    if let Some(hex) = value(&spec, "chip_color") {
        app.conds.toggle_color(&hex);
        app.request_query(true);
        cx.notify();
    }
    if let Some(ext) = value(&spec, "chip_ext") {
        app.conds.toggle_ext(&ext);
        app.request_query(true);
        cx.notify();
    }
    if value(&spec, "chip_uncategorized").as_deref().map(truthy) == Some(true) {
        app.conds.uncategorized = true;
        app.request_query(true);
        cx.notify();
    }
    if value(&spec, "chip_untagged").as_deref().map(truthy) == Some(true) {
        app.conds.untagged = true;
        app.request_query(true);
        cx.notify();
    }
    if let Some(panel) = value(&spec, "panel") {
        if matches!(panel.to_ascii_lowercase().as_str(), "open" | "1" | "true") {
            app.open_search_panel(window, cx);
            if let Some(q) = value(&spec, "panel_query") {
                app.search_panel_set_query(&q, window, cx);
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
        app.exif_open = true;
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
                if !app.items.is_empty() {
                    app.on_tile_right_click(0, pos, window, cx);
                }
            }
            "folder" => {
                let folder = app
                    .folders
                    .first()
                    .map(|f| (f.id.clone(), f.name.clone()));
                if let Some((id, name)) = folder {
                    app.context_menu = Some(ContextMenu {
                        kind: ContextMenuKind::Folder { id, name },
                        pos,
                    });
                    cx.notify();
                }
            }
            "tag" => {
                let tag = app.tags.first().map(|t| t.name.clone());
                if let Some(name) = tag {
                    app.context_menu = Some(ContextMenu {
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
                if let Some(folder) = app.folders.first() {
                    app.open_rename_folder_dialog(
                        folder.id.clone(),
                        folder.name.clone(),
                        window,
                        cx,
                    );
                }
            }
            "deletefolder" | "delete-folder" => {
                if let Some(folder) = app.folders.first() {
                    app.open_confirm_delete_folder_dialog(
                        folder.id.clone(),
                        folder.name.clone(),
                        cx,
                    );
                }
            }
            "purge" => {
                if let Some(id) = app
                    .selection
                    .first()
                    .cloned()
                    .or_else(|| app.items.first().map(|item| item.id.clone()))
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
                .selection
                .first()
                .cloned()
                .or_else(|| app.items.first().map(|item| item.id.clone()));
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
        start_command_watch(cx);
    }
}

/// 轮询 `FULLFOLD_DEVTOOLS_CMD` 指定的命令文件，供 Python 在真实点击后驱动动作。
///
/// 协议：`seq=<递增整数>;move=first:<文件夹名>` / `next=<次数>` / `view=snapshot|clean`。
/// 只执行比上次更大的 `seq`，天然幂等；每次执行后立即触达状态重写。
fn start_command_watch(cx: &mut Context<AppView>) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let task = cx.spawn(async move |this, cx| {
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
            let _ = this.update(cx, |app, cx| {
                apply_command(app, &pairs, cx);
                touch_state(app, cx);
            });
        }
    });
    task.detach();
}

/// 执行一条命令文件指令；动作全部走真实界面路径（与用户点击同一条链路）。
fn apply_command(app: &mut AppView, pairs: &[(String, String)], cx: &mut Context<AppView>) -> bool {
    let mut acted = false;
    app.devtools_hub.action_error = None;
    for (key, value) in pairs {
        match key.as_str() {
            "move" => {
                let Some(name) = value.strip_prefix("first:") else {
                    continue;
                };
                let folder = app.folders.iter().find(|f| f.name == name).cloned();
                let item = app.items.first().cloned();
                match (folder, item) {
                    (Some(folder), Some(item)) => {
                        app.add_items_to_folder(vec![item.id.clone()], folder.id.clone(), cx);
                        acted = true;
                    }
                    (None, _) => {
                        app.devtools_hub.action_error = Some(format!("folder-not-found:{name}"));
                    }
                    (_, None) => {
                        app.devtools_hub.action_error = Some("no-items".to_string());
                    }
                }
            }
            "next" => {
                let n = value.parse::<usize>().unwrap_or(1).clamp(1, 10);
                for _ in 0..n {
                    app.navigate_arrow("down", false, cx);
                }
                acted = true;
            }
            "view" => {
                let mode = match value.to_ascii_lowercase().as_str() {
                    "snapshot" => crate::ui::reader_pane::ReaderViewMode::Snapshot,
                    "clean" => crate::ui::reader_pane::ReaderViewMode::Clean,
                    _ => continue,
                };
                app.set_reader_view_mode(mode, cx);
                acted = true;
            }
            // 应用内切换库引导页（ASCII 整窗页）：`can_cancel=true` 允许 Esc / 返回关闭。
            "welcome" | "open_switch_library" => match value.to_ascii_lowercase().as_str() {
                "switch" | "open" | "1" | "true" => {
                    app.open_welcome(true);
                    acted = true;
                }
                "close" | "0" | "false" => {
                    app.close_welcome();
                    acted = true;
                }
                _ => {}
            },
            "theme" => {
                let pref = match value.to_ascii_lowercase().as_str() {
                    "light" => ThemePref::Light,
                    "dark" => ThemePref::Dark,
                    "system" => ThemePref::System,
                    _ => continue,
                };
                app.set_theme_pref(pref, cx);
                acted = true;
            }
            // Quiet 仓库行微动效取证：把悬停/入场补间冻结在指定进度逐帧截图。
            // `quiet_hover=<仓库名>:0.5`；`quiet_enter=<仓库名>:0.5`（按最后一个 ':' 切分）。
            "quiet_hover" => {
                if let Some((name, p)) = value.rsplit_once(':') {
                    if let Ok(p) = p.trim().parse::<f32>() {
                        if p.is_finite() {
                            app.quiet_motion_hold.hover =
                                Some((name.to_string(), p.clamp(0.0, 1.0)));
                            cx.notify();
                            acted = true;
                        }
                    }
                }
            }
            "quiet_enter" => {
                if let Some((name, p)) = value.rsplit_once(':') {
                    if let Ok(p) = p.trim().parse::<f32>() {
                        if p.is_finite() {
                            app.quiet_motion_hold.enter =
                                Some((name.to_string(), p.clamp(0.0, 1.0)));
                            cx.notify();
                            acted = true;
                        }
                    }
                }
            }
            "quiet_motion_clear" => {
                app.quiet_motion_hold = crate::motion::QuietMotionHold::default();
                app.quiet_hover_tweens.clear();
                app.quiet_enter = None;
                cx.notify();
                acted = true;
            }
            // 阅读器划词标注抽屉开合（与顶栏批注按钮同一状态路径）。
            "anno" => {
                let Some(clip) = &mut app.clip_reader else {
                    continue;
                };
                let next = match value.to_ascii_lowercase().as_str() {
                    "open" | "1" | "true" => true,
                    "close" | "0" | "false" => false,
                    "toggle" => !clip.annotations_open,
                    _ => continue,
                };
                if clip.annotations_open != next {
                    clip.annotations_open = next;
                    // 与真实按钮一致：状态变化必须调度重绘，否则矩形探针停在旧帧。
                    cx.notify();
                }
                acted = true;
            }
            // 阅读器专注模式（侧栏与剪藏列表收起），用于核验超宽窗口下的并排布局。
            "focus" => {
                if value.eq_ignore_ascii_case("toggle") {
                    app.toggle_clip_focus(cx);
                    acted = true;
                }
            }
            // 收起启动提示卡（如全局快捷键冲突），避免遮挡阅读区右上角的取证。
            "notice" | "notices" => {
                if app.notices.cards.is_empty() {
                    continue;
                }
                if matches!(
                    value.to_ascii_lowercase().as_str(),
                    "dismiss" | "clear" | "close" | "1" | "true"
                ) {
                    app.notices.cards.clear();
                    cx.notify();
                    acted = true;
                }
            }
            // 打开设置页签（`seq=<n>;settings=extension`），供真实点击前后的截图核对。
            "settings" => {
                if let Some(tab) = settings_tab(value) {
                    app.open_settings(tab, cx);
                    acted = true;
                }
            }
            // 打开「设置 → 连接」并展开 Quiet 卡片（截图导出目标与命令行入口）。
            "conn_quiet" => {
                if matches!(
                    value.to_ascii_lowercase().as_str(),
                    "open" | "1" | "true"
                ) {
                    app.open_settings(crate::ui::settings_modal::SettingsTab::Connections, cx);
                    app.conn_quiet_open = true;
                    acted = true;
                }
            }
            // Quiet 图库：导入第一张图片到指定文件夹（`inbox` / `收件箱` / `-` = 收件箱），
            // 走与右键菜单同一管线。
            "quiet_import" => {
                let Some(image) = first_quiet_image(app) else {
                    app.devtools_hub.action_error = Some("no-quiet-images".to_string());
                    continue;
                };
                let root = match &app.quiet_gallery_root {
                    Some(root) => root.clone(),
                    None => {
                        app.devtools_hub.action_error = Some("no-quiet-root".to_string());
                        continue;
                    }
                };
                let target = value.trim();
                let folder = if matches!(target, "" | "-" | "inbox" | "收件箱") {
                    None
                } else {
                    app.folders
                        .iter()
                        .find(|f| f.name == target)
                        .map(|f| f.id.clone())
                };
                app.import_quiet_image(image.abs_path(&root), folder, cx);
                acted = true;
            }
            // Quiet 图库：打开第一张图片的灯箱。
            "quiet_open" => {
                if let Some(image) = first_quiet_image(app) {
                    app.open_quiet_image_preview(&image);
                    acted = true;
                } else {
                    app.devtools_hub.action_error = Some("no-quiet-images".to_string());
                }
            }
            // Quiet 图库：重新扫描（与页头刷新按钮同一路径）。
            "quiet_refresh" => {
                if let crate::NavSel::QuietRepo(id) = app.nav.clone() {
                    app.request_quiet_repo_scan(&id);
                }
                acted = true;
            }
            "quiet_close_preview" => {
                if app.image_preview.is_some() {
                    app.close_image_preview();
                    // 真实键盘/点击会持续出帧，tick 能收尾；后台命令没有帧源，
                    // 淡出时长后异步强制收尾，保证 E2E 状态可观测。
                    let task = cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(
                                crate::OVERLAY_OUT_MS as u64 + 120,
                            ))
                            .await;
                        let _ = this.update(cx, |app, cx| {
                            let closing = app
                                .image_preview
                                .as_ref()
                                .map(|preview| preview.closing)
                                .unwrap_or(false);
                            if closing {
                                app.image_preview = None;
                                #[cfg(feature = "devtools")]
                                {
                                    app.dev_dirty = true;
                                }
                                cx.notify();
                            }
                        });
                    });
                    task.detach();
                    acted = true;
                }
            }
            _ => {}
        }
    }
    acted
}

fn context_menu_name(menu: &ContextMenu) -> &'static str {
    match &menu.kind {
        ContextMenuKind::Item(_) => "item",
        ContextMenuKind::Folder { .. } => "folder",
        ContextMenuKind::Tag(_) => "tag",
        ContextMenuKind::TrashNav => "trash",
        ContextMenuKind::FolderAdd => "folder-add",
        ContextMenuKind::QuietRepo { .. } => "quiet-repo",
        ContextMenuKind::QuietImage { .. } => "quiet-image",
        ContextMenuKind::QuietPreview { .. } => "quiet-preview",
    }
}

/// Quiet 图库状态：阶段、分组映射与总量，供 E2E 断言入口、分组与计数。
fn quiet_gallery_json(app: &crate::AppView) -> serde_json::Value {
    use crate::ui::quiet_gallery_view::QuietGalleryPhase;
    let active_repo = match &app.nav {
        crate::NavSel::QuietRepo(id) => Some(id.clone()),
        _ => None,
    };
    let repos = app
        .quiet_repos
        .iter()
        .map(|repo| {
            serde_json::json!({
                "id": repo.id,
                "name": repo.name,
                "path": repo.path,
                "available": repo.available,
                "count": app.quiet_repo_counts.get(&repo.id),
            })
        })
        .collect::<Vec<_>>();
    let mut value = match &app.quiet_gallery {
        QuietGalleryPhase::Hidden => serde_json::json!({"phase": "hidden"}),
        QuietGalleryPhase::Loading => serde_json::json!({"phase": "loading"}),
        QuietGalleryPhase::Error(message) => serde_json::json!({
            "phase": "error",
            "error": message,
        }),
        QuietGalleryPhase::Ready(gallery) => serde_json::json!({
            "phase": "ready",
            "total": gallery.total_images,
            "root": app.quiet_gallery_root.as_ref().map(|r| r.display().to_string()),
            "scan_ms": app.quiet_scan_ms,
            "cache_used": app.quiet_cache_used,
            // 平铺视图（当前形态）：去重排序后的前 40 条，供 E2E 断言顺序与去重。
            "flat_total": app.quiet_flat.len(),
            "flat": app.quiet_flat.iter().take(40).map(|i| i.rel.clone()).collect::<Vec<_>>(),
            // 按文档分组（保留的旧模型）：入口不再展示，仅供回归对照。
            "groups": gallery.groups.iter().map(|doc| serde_json::json!({
                "title": doc.title,
                "folder": doc.folder,
                "images": doc.images.len(),
                "rels": doc.images.iter().map(|i| i.rel.clone()).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "uncategorized": gallery.uncategorized.len(),
            "pending": app.quiet_gallery_pending,
            // 布局映射（与图库同一套计算）：模式/列数/瓦片宽/行数，供 E2E 断言滑块与模式生效。
            "layout": {
                "mode": app.quiet_layout_key.0,
                "cols": app.quiet_layout_key.1,
                "tile_w": app.quiet_layout_key.3 as f32 / 2.0,
                "rows": app.quiet_rows.len(),
            },
            "progress": app.quiet_scan_progress.map(|p| serde_json::json!({
                "phase": match p.phase {
                    fullfold_core::quiet_gallery::ScanPhase::Walking => "walking",
                    fullfold_core::quiet_gallery::ScanPhase::ParsingDocs => "parsing",
                    fullfold_core::quiet_gallery::ScanPhase::Assembling => "assembling",
                },
                "images": p.images,
                "docs_done": p.docs_done,
                "docs_total": p.docs_total,
            })),
            "scan_cancel": app.quiet_scan_cancel.is_some(),
        }),
    };
    if let Some(obj) = value.as_object_mut() {
        obj.insert("active_repo".into(), serde_json::json!(active_repo));
        obj.insert("loaded_repo".into(), serde_json::json!(app.quiet_loaded_repo));
        obj.insert("repos".into(), serde_json::json!(repos));
        obj.insert(
            "picker_open".into(),
            serde_json::json!(app.quiet_repo_picker.is_some()),
        );
        obj.insert(
            "preview".into(),
            match &app.image_preview {
                Some(st) if matches!(st.anchor, crate::ImagePreviewAnchor::QuietGallery) => {
                    serde_json::json!({
                        "open": true,
                        "index": st.quiet_index,
                        "total": app.quiet_flat.len(),
                        "info_open": st.info_open,
                        "path": st.path.display().to_string(),
                    })
                }
                _ => serde_json::json!({"open": false}),
            },
        );
    }
    value
}

/// 第一张 Quiet 图片（平铺顺序）；E2E 命令用。
fn first_quiet_image(app: &crate::AppView) -> Option<fullfold_core::quiet_gallery::QuietImage> {
    app.quiet_flat.first().cloned()
}

fn nav_name(nav: &crate::NavSel) -> &'static str {
    match nav {
        crate::NavSel::All => "all",
        crate::NavSel::Unread => "unread",
        crate::NavSel::Inbox => "inbox",
        crate::NavSel::Archived => "archived",
        crate::NavSel::Highlighted => "highlighted",
        crate::NavSel::Uncategorized => "uncategorized",
        crate::NavSel::Untagged => "untagged",
        crate::NavSel::Tag(_) => "tag",
        crate::NavSel::Folder(_) => "folder",
        crate::NavSel::Trash => "trash",
        crate::NavSel::QuietRepo(_) => "quiet-repo",
    }
}

fn snapshot_state_name(state: &crate::snapshot_webview::SnapshotState) -> String {
    use crate::snapshot_webview::SnapshotState;
    match state {
        SnapshotState::Idle => "Idle".to_string(),
        SnapshotState::Creating => "Creating".to_string(),
        SnapshotState::Ready => "Ready".to_string(),
        SnapshotState::Failed(reason) => format!("Failed: {reason}"),
    }
}

fn write_state_at(path: &Path, app: &AppView, phase: &str, opened_fallback: &str) {
    let overlay = app.overlay.as_ref();
    let clip = app.clip_reader.as_ref();
    let displayed = clip.and_then(|c| c.item.as_ref()).map(|i| i.id.clone());
    let opened = clip
        .map(|c| c.id.clone())
        .or_else(|| app.sel_item.as_ref().map(|(id, _, _)| id.clone()))
        .or_else(|| overlay.and_then(|o| o.item_id.clone()))
        .unwrap_or_else(|| opened_fallback.to_string());
    let counts = &app.counts;
    let folders: Vec<serde_json::Value> = app
        .folders
        .iter()
        .map(|folder| {
            serde_json::json!({
                "id": folder.id,
                "name": folder.name,
                "parent": folder.parent,
                "item_count": folder.item_count,
            })
        })
        .collect();
    let rects = &app.devtools_hub.rects;
    // 浏览器插件版本（设置页与启动提示的证据）：实时桥优先，桥未启动时用启动时读到的记录。
    let extension_reports: Vec<fullfold_bridge::ExtensionBrowserReport> = match &app.bridge {
        Some(handle) => handle.extension_info().browsers.into_values().collect(),
        None => app.extension_reports.clone(),
    };
    let bundled_extension = crate::extension_version::bundled_version();
    let outdated_extensions =
        crate::extension_version::outdated_browsers(&extension_reports, bundled_extension);
    let extension_json = serde_json::json!({
        "bundled": bundled_extension,
        "prompted": app.settings.extension_prompted,
        "browsers": extension_reports
            .iter()
            .map(|report| serde_json::json!({
                "browser": report.browser.clone(),
                "version": report.version.clone(),
                "seen_at": report
                    .seen_at
                    .duration_since(web_time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
            }))
            .collect::<Vec<_>>(),
        "outdated": outdated_extensions
            .iter()
            .map(|browser| serde_json::json!({
                "browser": browser.browser.clone(),
                "version": browser.version.clone(),
            }))
            .collect::<Vec<_>>(),
    });
    let body = serde_json::json!({
        "phase": phase,
        "pid": std::process::id(),
        "version": crate::version::display(),
        "space": app.space.as_str(),
        "theme": app.theme_pref.as_str(),
        "settings_tab": app.settings_tab.map(settings_tab_name),
        "dev_samples": app.dev_samples_state,
        "reader_line_height": app.settings.reader_line_height,
        "reader_width": app.settings.reader_width,
        "total": app.total,
        "nav": nav_name(&app.nav),
        "opened": opened,
        "settings_open": app.settings_tab.is_some(),
        "notices": app
            .notices
            .cards
            .iter()
            .map(|card| card.key.clone())
            .collect::<Vec<_>>(),
        "extension": extension_json,
        "clip_reader": clip.map(|c| c.id.clone()),
        "reader_item": displayed,
        "reader_article": clip
            .and_then(|c| c.item.as_ref())
            .map(|i| i.kind == crate::api::ItemKind::Article),
        "reader_ready": clip.and_then(|c| c.item.as_ref()).is_some(),
        "reader_pending_find": clip.and_then(|c| c.pending_find.clone()),
        "reader_scroll_top": clip.and_then(|c| c.last_scroll_top),
        "reader_has_snapshot": clip.map(|c| c.snapshot.is_some()).unwrap_or(false),
        "reader_view": clip.map(|c| match c.view_mode {
            crate::ui::reader_pane::ReaderViewMode::Clean => "clean",
            crate::ui::reader_pane::ReaderViewMode::Snapshot => "snapshot",
        }),
        "snapshot_state": snapshot_state_name(&app.snapshot_webview.state()),
        "scale_factor": app.dev_scale,
        "viewport": { "w": app.viewport_w, "h": app.viewport_h },
        "selection": app.selection.len(),
        "image_preview": app.image_preview.as_ref().map(|p| serde_json::json!({
            "open": true,
            "path": p.path.display().to_string(),
            "anchor": match &p.anchor {
                crate::ImagePreviewAnchor::Reader { .. } => "reader",
                crate::ImagePreviewAnchor::QuietGallery => "quiet-gallery",
            },
        })),
        "quiet_gallery": quiet_gallery_json(app),
        "quiet_motion": {
            "hover": app.quiet_motion_hold.hover.as_ref().map(|(_, p)| *p).unwrap_or_else(|| {
                app.quiet_hover_tweens
                    .values()
                    .map(|tw| tw.value(std::time::Instant::now()))
                    .fold(0.0f32, f32::max)
            }),
            "hover_rows": app
                .quiet_hover_tweens
                .iter()
                .map(|(k, tw)| (k.clone(), serde_json::json!(tw.value(std::time::Instant::now()))))
                .collect::<serde_json::Map<String, serde_json::Value>>(),
            "enter": app.quiet_enter.as_ref().map(|(id, tw)| serde_json::json!({
                "repo": id,
                "value": tw.value(std::time::Instant::now()),
            })),
            "hold_hover": app.quiet_motion_hold.hover.as_ref().map(|(name, p)| serde_json::json!({
                "repo": name,
                "value": p,
            })),
            "hold_enter": app.quiet_motion_hold.enter.as_ref().map(|(name, p)| serde_json::json!({
                "repo": name,
                "value": p,
            })),
        },
        "quiet_repo_picker": app.quiet_repo_picker.as_ref().map(|picker| serde_json::json!({
            "loading": picker.loading,
            "has_cli": picker.bin.is_some(),
            "error": picker.error,
            "libraries": picker.libraries.iter().map(|lib| serde_json::json!({
                "name": lib.name,
                "path": lib.path,
                "available": lib.available,
                "default": lib.is_default,
            })).collect::<Vec<_>>(),
        })),
        "marquee_active": app.marquee.as_ref().map(|m| m.active).unwrap_or(false),
        "toc_len": clip.map(|c| c.toc.len()).unwrap_or(0),
        "anno_open": clip.map(|c| c.annotations_open).unwrap_or(false),
        "anno_mode": clip.and_then(|c| c.anno_mode).map(|m| match m {
            crate::ui::reader_pane::AnnoDrawerMode::SideBySide => "side",
            crate::ui::reader_pane::AnnoDrawerMode::Overlay => "overlay",
        }),
        "toc_current": clip.and_then(|c| c.toc_current),
        "toc_open": clip.map(|c| c.toc_open()).unwrap_or(false),
        "toc_pinned": clip.map(|c| c.toc_pinned).unwrap_or(false),
        "toc_hovered": clip.map(|c| c.toc_hovered).unwrap_or(false),
        "toc_dismissed": clip.map(|c| c.toc_dismissed).unwrap_or(false),
        "toc_scroll_start": app.dev_toc_scroll_start,
        "toc_blocks": clip.map(|c| c.toc.iter().map(|e| e.block_ix).collect::<Vec<_>>()),
        "overlay": overlay.map(|o| match o.mode {
            PreviewMode::QuickLook => "quicklook",
            PreviewMode::Detail => "detail",
        }),
        "overlay_item": overlay.and_then(|o| o.item_id.clone()),
        "popup": app.popup.map(popup_name),
        "context_menu": app.context_menu.as_ref().map(context_menu_name),
        "inspector_open": !app.inspector_state.collapsed(),
        "exif_open": app.exif_open,
        "view_mode": app.view_mode.as_str(),
        "search": (!app.search_text.trim().is_empty()).then(|| app.search_text.trim()),
        "search_open": app.search_open,
        "conditions": {
            "tags": app.conds.tags.clone(),
            "folders": app.conds.folders.clone(),
            "kinds": app
                .conds
                .kinds
                .iter()
                .map(|k| match k {
                    crate::api::ItemKind::Image => "image",
                    crate::api::ItemKind::Article => "article",
                    crate::api::ItemKind::Video => "video",
                })
                .collect::<Vec<_>>(),
            "colors": app.conds.colors.clone(),
            "exts": app.conds.exts.clone(),
            "uncategorized": app.conds.uncategorized,
            "untagged": app.conds.untagged,
            "count": app.conds.count(),
        },
        "panel_open": app.search_panel.is_some(),
        "panel_query": app.search_panel.as_ref().map(|p| p.query.clone()),
        "panel_scope": app.search_panel.as_ref().map(|p| format!("{:?}", p.scope)),
        "panel_selected": app.search_panel.as_ref().map(|p| p.selected),
        "panel_hits": app
            .search_panel
            .as_ref()
            .map(|p| p.title_hits.len() + p.body_hits.len()),
        "panel_title_hits": app.search_panel.as_ref().map(|p| p.title_hits.len()),
        "panel_title_total": app.search_panel.as_ref().map(|p| p.title_total),
        "panel_body_hits": app.search_panel.as_ref().map(|p| p.body_hits.len()),
        "panel_body_total": app.search_panel.as_ref().map(|p| p.body_total),
        "panel_body_snippets": app
            .search_panel
            .as_ref()
            .map(|p| p.body_hits.iter().map(|b| b.snippet.clone()).collect::<Vec<_>>()),
        "panel_recents": app.panel_recents.clone(),
        "welcome_open": app.welcome.is_some(),
        "welcome_can_cancel": app.welcome.as_ref().map(|w| w.can_cancel),
        "quiet_open": app.quiet_dialog.is_some(),
        "quiet_exporting": app.quiet_dialog.as_ref().map(|q| q.exporting),
        "quiet_library": app.quiet_dialog.as_ref().map(|q| q.selected_lib.clone()),
        "quiet_folder": app.quiet_dialog.as_ref().map(|q| q.selected_folder.clone()),
        "quiet_search": app.quiet_dialog.as_ref().map(|q| q.search_text.clone()),
        "quiet_highlight": app.quiet_dialog.as_ref().map(|q| q.include_highlights),
        "quiet_open_after": app.quiet_dialog.as_ref().map(|q| q.open_after),
        "quiet_lib_menu": app.quiet_dialog.as_ref().map(|q| q.lib_menu_open),
        "quiet_folder_count": app.quiet_dialog.as_ref().map(|q| q.folders.len()),
        "quiet_libraries": app
            .quiet_dialog
            .as_ref()
            .map(|q| q.libraries.iter().map(|l| l.name.clone()).collect::<Vec<_>>())
            .unwrap_or_default(),
        "quiet_error": app
            .quiet_dialog
            .as_ref()
            .and_then(|q| q.error.clone()),
        "counts": {
            "all": counts.all,
            "inbox": counts.inbox,
            "archived": counts.archived,
            "favorite": counts.favorite,
            "uncategorized": counts.uncategorized,
            "untagged": counts.untagged,
            "unread": counts.unread,
            "highlighted": counts.highlighted,
            "trashed": counts.trashed,
        },
        "folders": folders,
        "rects": {
            "inspector_toggle": rect_json(&rects.inspector_toggle),
            "inspector_panel": rect_json(&rects.inspector_panel),
            "sidebar_inbox_row": rect_json(&rects.sidebar_inbox_row),
            "sidebar_folder_first": rect_json(&rects.sidebar_folder_first),
            "sidebar_tag_first": rect_json(&rects.sidebar_tag_first),
            "chip_clear_all": rect_json(&rects.chip_clear_all),
            "sidebar_title": rect_json(&rects.sidebar_title),
            "sidebar_add_btn": rect_json(&rects.sidebar_add_btn),
            "reader_header": rect_json(&rects.reader_header),
            "reader_pane": rect_json(&rects.reader_pane),
            "reader_seg": rect_json(&rects.reader_seg),
            "settings_theme_seg": rect_json(&rects.settings_theme_seg),
            "settings_space_seg": rect_json(&rects.settings_space_seg),
            "settings_lh_seg": rect_json(&rects.settings_lh_seg),
            "settings_rw_seg": rect_json(&rects.settings_rw_seg),
            "inspector_preview": rect_json(&rects.inspector_preview),
            "inspector_palette": rect_json(&rects.inspector_palette),

            "toc_panel": rect_json(&rects.toc_panel),
            "toc_rail": rect_json(&rects.toc_rail),
            "toc_first_item": rect_json(&rects.toc_first_item),
            "reader_article_col": rect_json(&rects.reader_article_col),
            "reader_anno_drawer": rect_json(&rects.reader_anno_drawer),
            "gallery_tile_first": rect_json(&rects.gallery_tile_first),
            "quiet_card_first": rect_json(&rects.quiet_card_first),
            "quiet_import_inbox_row": rect_json(&rects.quiet_import_inbox_row),
            "quiet_import_folder_first": rect_json(&rects.quiet_import_folder_first),
            "sidebar_folder_add": rect_json(&rects.sidebar_folder_add),
            "folder_add_new": rect_json(&rects.folder_add_new),
            "folder_add_quiet": rect_json(&rects.folder_add_quiet),
            "quiet_repo_picker": rect_json(&rects.quiet_repo_picker),
            "quiet_repo_picker_first": rect_json(&rects.quiet_repo_picker_first),
            "sidebar_quiet_repo_first": rect_json(&rects.sidebar_quiet_repo_first),
            "quiet_repo_remove_item": rect_json(&rects.quiet_repo_remove_item),
            "dock_view_waterfall": rect_json(&rects.dock_view_waterfall),
            "dock_view_rows": rect_json(&rects.dock_view_rows),
            "dock_view_list": rect_json(&rects.dock_view_list),
            "dock_zoom_out": rect_json(&rects.dock_zoom_out),
            "dock_zoom_in": rect_json(&rects.dock_zoom_in),
            "quiet_prev": rect_json(&rects.quiet_prev),
            "quiet_next": rect_json(&rects.quiet_next),
            "quiet_info": rect_json(&rects.quiet_info),
            "clip_card_first": rect_json(&rects.clip_card_first),
            "drag_ghost": rect_json(&drag_ghost_slot()),

            "quiet_dialog": rect_json(&rects.quiet_dialog),
            "quiet_lib_select": rect_json(&rects.quiet_lib_select),
            "quiet_search": rect_json(&rects.quiet_search),
            "quiet_new_folder": rect_json(&rects.quiet_new_folder),
            "quiet_folder_list": rect_json(&rects.quiet_folder_list),
            "quiet_opt_hl": rect_json(&rects.quiet_opt_hl),
            "quiet_opt_open": rect_json(&rects.quiet_opt_open),
            "quiet_submit": rect_json(&rects.quiet_submit),
            "quiet_cancel": rect_json(&rects.quiet_cancel),
            "quiet_xml": rect_json(&rects.quiet_xml),
            "quiet_close": rect_json(&rects.quiet_close),
            "notice_action": rect_json(&rects.notice_action),
            "notice_close": rect_json(&rects.notice_close),

        },
        "dev_action_error": app.devtools_hub.action_error,
        "dev_last_seq": app.devtools_hub.last_seq,
        "dev_cmd_path": app
            .devtools_hub
            .cmd_path
            .as_ref()
            .map(|p| p.display().to_string()),
    });
    let bytes = serde_json::to_vec_pretty(&body).unwrap_or_default();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // 先写临时文件再替换：截图脚本轮询读取时不会读到半截 JSON。
    let tmp = path.with_extension("json.tmp");
    let _ = std::fs::write(&tmp, &bytes);
    #[cfg(target_os = "windows")]
    let _ = std::fs::remove_file(path);
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::write(path, &bytes);
    }
}

/// 把启动阶段解析出的空间 / 主题字符串转成枚举；无效值忽略。
pub(crate) fn startup_space() -> Option<AppSpace> {
    match startup_value("space")?.to_ascii_lowercase().as_str() {
        "clips" | "clip" => Some(AppSpace::Clips),
        "gallery" => Some(AppSpace::Gallery),
        _ => None,
    }
}

pub(crate) fn startup_theme() -> Option<ThemePref> {
    match startup_value("theme")?.to_ascii_lowercase().as_str() {
        "light" => Some(ThemePref::Light),
        "dark" => Some(ThemePref::Dark),
        "system" => Some(ThemePref::System),
        _ => None,
    }
}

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
        assert_eq!(super::popup_name(crate::PopupKind::ReaderShare), "share");
        assert!(super::truthy("1"));
        assert!(super::truthy("TRUE"));
        assert!(!super::truthy("0"));
        assert!(!super::truthy("off"));
    }
}
