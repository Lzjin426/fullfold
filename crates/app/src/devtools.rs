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
//!   `welcome_can_cancel` / `rects`（逻辑 px 的 `inspector_toggle`、
//!   `inspector_panel`、`sidebar_inbox_row`、`sidebar_title`、
//!   `sidebar_collapse_btn`、`reader_header`、`reader_pane`、`reader_seg`、`clip_card_first`、
//!   `drag_ghost`）；
//! - 任意状态变化后 80ms 节流重写 `phase="live"`，供 Python 轮询点击后的最新状态；
//! - `FULLFOLD_DEVTOOLS_CMD` 指定命令文件，脚本写 `seq=<递增>;move=first:<文件夹>`
//!   （走真实 `add_items_to_folder` 路径）/ `next=<次数>` / `view=snapshot|clean` /
//!   `welcome=switch|close` / `theme=light|dark|system` /
//!   `panel_query=<词>` / `panel_scope=all|images|clips` / `panel_clear=1` /
//!   `anno=open|close|toggle` / `focus=toggle` / `notice=dismiss` /
//!   `preview=quicklook|detail|close` /
//!   `zoom=in|out|reset|double|fit` / `wheel=<dy>[:zoom]` / `pinch=<delta>`
//!   （缩放类命令作用于当前打开的预览层）/ `quiet_scan=walking|parsing|off`
//!   （外部仓库首次扫描加载态截图，仅 devtools 构建可用），
//!   应用每 150ms 轮询执行一次更大的 `seq`。
//!
//! 示例：
//! `FULLFOLD_DEVTOOLS="space=gallery;open=first;overlay=quicklook;state=<temp>/fullfold-state.json"`

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::*;

use crate::api::ItemKind;
use crate::ui::settings_modal::settings_tab;
use crate::{AppSpace, AppView, ContextMenu, ContextMenuKind, PopupKind, PreviewMode, ThemePref};

/// devtools 运行时枢纽：状态文件、命令文件、矩形探针与节流写盘状态。
pub(crate) struct DevHub {
    pub state_path: Option<PathBuf>,
    pub cmd_path: Option<PathBuf>,
    pub rects: RectSlots,
    /// devtools 观测筛选浮层内部真实滚动偏移；不参与生产交互。
    pub popup_scroll: gpui_kit::ScrollHandle,
    pub action_error: Option<String>,
    /// 最近一次切回空间/导航首帧滚动恢复探针：(目标偏移, 首帧实际偏移)。
    pub scroll_restore: Option<(f32, f32)>,
    pub pending_mount_pick: Option<String>,
    pub last_skipped_links: usize,
    pub window_id: Option<u64>,
    pub window_active: bool,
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
            popup_scroll: gpui_kit::ScrollHandle::new(),
            action_error: None,
            scroll_restore: None,
            pending_mount_pick: None, last_skipped_links: 0, window_id: None, window_active: false,
            last_seq: 0,
            write_scheduled: false,
            write_wanted: false,
        }
    }
}

/// 最近一次真实链接点击目标（仅 devtools），供徽章链接回归脚本读取。
static LAST_OPENED_URL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// 记录链接点击；`FULLFOLD_DEVTOOLS_INTERCEPT_URLS=1` 时拦截外链弹起。
pub(crate) fn intercept_open_url(url: &str) -> bool {
    if let Ok(mut slot) = LAST_OPENED_URL.lock() { *slot = Some(url.to_string()); }
    std::env::var("FULLFOLD_DEVTOOLS_INTERCEPT_URLS").ok().is_some_and(|v| truthy(&v))
}

pub(crate) fn last_opened_url() -> Option<String> {
    LAST_OPENED_URL.lock().ok().and_then(|slot| slot.clone())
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
        let _ = this.update(cx, |app, cx| {
            app.devtools_hub.write_scheduled = false;
            if !app.devtools_hub.write_wanted {
                return;
            }
            app.devtools_hub.write_wanted = false;
            if let Some(path) = app.devtools_hub.state_path.clone() {
                let probe = matrix_probe::snapshot(app, cx);
                write_state_at(&path, app, "live", "", probe);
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
    app.collection
        .items
        .iter()
        .position(|item| item.id == target || item.title.contains(target))
}

/// 第一条可全屏预览的素材（图片）；文章不能进快看或内嵌详情。
fn preview_target(app: &AppView) -> Option<usize> {
    app.collection
        .items
        .iter()
        .position(|item| matches!(item.kind, ItemKind::Image | ItemKind::Video))
}

fn popup_kind(name: &str) -> Option<PopupKind> {
    match name.to_ascii_lowercase().as_str() {
        "share" | "export" | "reader_share" | "more" | "reader_more" => Some(PopupKind::ReaderMore),
        "filter" | "filters" => Some(PopupKind::Filter),
        "import" | "import_menu" => Some(PopupKind::ImportMenu),
        _ => None,
    }
}

fn popup_name(kind: PopupKind) -> &'static str {
    match kind {
        PopupKind::Filter => "filter",
        PopupKind::ImportMenu => "import",
        PopupKind::ExternalRepoAdd => "external-add",
        PopupKind::ReaderMore => "more",
    }
}

/// 设置页签名称（截图与 E2E 用）。
fn settings_tab_name(tab: crate::ui::settings_modal::SettingsTab) -> &'static str {
    use crate::ui::settings_modal::SettingsTab;
    match tab {
        SettingsTab::Extension => "extension",
        SettingsTab::General => "general",
        SettingsTab::Shortcuts => "shortcuts",
        SettingsTab::Reader => "reader",
        SettingsTab::Storage => "storage",
        SettingsTab::Migration => "migration",
        SettingsTab::Translation => "translation",
        SettingsTab::Connections => "connections",
        SettingsTab::Agent => "agent",
        SettingsTab::Advanced => "advanced",
        SettingsTab::Guide => "guide",
        SettingsTab::Feedback => "feedback",
        SettingsTab::About => "about",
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
                .quiet
                .repos
                .first()
                .map(|repo| crate::NavSel::QuietRepo(repo.id.clone())),
            other => app
                .quiet
                .repos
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
            .collection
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

    // 真窗口视觉巡检：多选（`multi=id1|id2`，与列表 Cmd/Shift 多选同一条加载路径）。
    if let Some(list) = value(&spec, "multi") {
        let ids: Vec<String> = list
            .split('|')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        let valid: Vec<String> = ids
            .into_iter()
            .filter(|id| app.collection.items.iter().any(|i| &i.id == id))
            .collect();
        if !valid.is_empty() {
            app.collection.anchor_ix = app.collection.items.iter().position(|i| i.id == valid[0]);
            app.collection.selection = valid;
            app.load_selection();
            cx.notify();
        }
    }

    // 搜索 P1 截图证据：就地搜索词 / 条件芯片 / Ctrl+K 面板。
    if let Some(text) = value(&spec, "search") {
        app.apply_inplace_search_text(&text, window, cx);
        app.navigation.search_open =
            value(&spec, "search_open").as_deref().map(truthy) != Some(false);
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
            .collection
            .folders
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

    // 独立对照窗截图：首张图片打开独立对照窗。
    if matches!(
        value(&spec, "compare")
            .map(|v| v.to_ascii_lowercase())
            .as_deref(),
        Some("1" | "true" | "open" | "yes" | "on")
    ) && let Some(ix) = preview_target(app)
    {
        let id = app.collection.items[ix].id.clone();
        let anchor = crate::ui::compare_window::window_center_global(window);
        app.open_compare_window_gallery(&id, Some(anchor), cx);
        cx.notify();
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
                        app.open_preview_with_window(ix, window, cx);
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
                    .collection
                    .folders
                    .first()
                    .map(|f| (f.id.clone(), f.name.clone()));
                if let Some((id, name)) = folder {
                    app.show_context_menu(ContextMenu {
                        kind: ContextMenuKind::Folder { id, name },
                        pos,
                    });
                    cx.notify();
                }
            }
            "tag" => {
                let tag = app.collection.tags.first().map(|t| t.name.clone());
                if let Some(name) = tag {
                    app.show_context_menu(ContextMenu {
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

    // 统一弹窗截图证据：`dialog=newfolder|rename|deletefolder|purge|emptytrash`。
    if let Some(kind) = value(&spec, "dialog") {
        match kind.to_ascii_lowercase().as_str() {
            "newfolder" | "new-folder" => {
                app.open_new_folder_dialog(None, None, window, cx);
            }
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
                    .collection
                    .selection
                    .first()
                    .cloned()
                    .or_else(|| app.collection.items.first().map(|item| item.id.clone()))
                {
                    app.open_confirm_purge_dialog(vec![id], cx);
                }
            }
            "emptytrash" | "empty-trash" => app.open_confirm_empty_trash_dialog(cx),
            other => {
                commands_matrix::apply_dialog_spec(app, other, cx);
            }
        }
        cx.notify();
    }

    // 设置内嵌套清空回收站确认（仅自动化验证设置层与二次确认逐层退出）。
    if value(&spec, "storage_confirm").as_deref().map(truthy) == Some(true) {
        app.open_storage_empty_trash_confirm(cx);
        cx.notify();
    }

    // 真窗口 E2E / 截图：直接打开统一导出弹窗（Quiet 或 Obsidian 预设目标）。
    if let Some(mode) = value(&spec, "export").or_else(|| value(&spec, "quiet")) {
        let target = if value(&spec, "export").is_some() {
            crate::ui::quiet_modal::ExportTarget::from_str(&mode)
                .unwrap_or(crate::ui::quiet_modal::ExportTarget::Quiet)
        } else if matches!(
            mode.to_ascii_lowercase().as_str(),
            "open" | "1" | "true" | "first"
        ) {
            crate::ui::quiet_modal::ExportTarget::Quiet
        } else {
            crate::ui::quiet_modal::ExportTarget::from_str(&mode)
                .unwrap_or(crate::ui::quiet_modal::ExportTarget::Quiet)
        };
        let id = app
            .collection
            .selection
            .first()
            .cloned()
            .or_else(|| app.collection.items.first().map(|item| item.id.clone()));
        if let Some(id) = id {
            app.open_export_dialog(vec![id], target, window, cx);
            if value(&spec, "export_folder").as_deref().map(truthy) == Some(true) {
                let new_folder =
                    value(&spec, "export_new_folder").as_deref().map(truthy) == Some(true);
                if target == crate::ui::quiet_modal::ExportTarget::Obsidian {
                    if let Some(q) = &mut app.quiet_integration.quiet_dialog {
                        q.obsidian.folder_picker_open = true;
                        q.obsidian.vault_menu_open = false;
                    }
                    if new_folder {
                        app.start_obsidian_new_folder_input(window, cx);
                    }
                } else {
                    if let Some(q) = &mut app.quiet_integration.quiet_dialog {
                        q.folder_picker_open = true;
                        q.lib_menu_open = false;
                    }
                    if new_folder {
                        app.start_quiet_new_folder_input(window, cx);
                    }
                }
                cx.notify();
            }
        }
    }

    if let Some(apple) = value(&spec, "apple") {
        apply_command(app, &[("apple".to_string(), apple)], window, cx);
        cx.notify();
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
        let path_for_live = path.clone();
        app.devtools_hub.state_path = Some(path.clone());
        let applied_probe = matrix_probe::snapshot(app, cx);
        write_state_at(&path, app, "applied", &opened, applied_probe);
        let delay = value(&spec, "state_delay_ms")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(1500);
        let settled_opened = opened.clone();
        let settled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let settled_timer = settled.clone();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay))
                .await;
            let _ = this.update(cx, |app, cx| {
                // settled 只在启动阶段写一次；真实交互后的状态由 touch_state 节流续写。
                settled_timer.store(true, std::sync::atomic::Ordering::SeqCst);
                let probe = matrix_probe::snapshot(app, cx);
                write_state_at(&path, app, "settled", &settled_opened, probe);
            });
        });
        task.detach();
        // 交互状态心跳（仅 devtools）：真实点击/视频时钟/标注面板变化都能在 250ms 内落盘。
        // 已到达 settled 后保持 settled 相位，避免心跳把一次性就绪信号覆盖成 live 导致等待脚本竞态超时。
        let live_path = PathBuf::from(&path_for_live);
        let live_opened = opened.clone();
        let live = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(240))
                    .await;
                let alive = this
                    .update(cx, |app, cx| {
                        let phase = if settled.load(std::sync::atomic::Ordering::SeqCst) {
                            "settled"
                        } else {
                            "live"
                        };
                        let probe = matrix_probe::snapshot(app, cx);
                        write_state_at(&live_path, app, phase, &live_opened, probe);
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        });
        live.detach();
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
mod commands_export;
mod commands_external;
mod commands_matrix;
mod commands_mount; mod commands_popout; mod commands_reader;
mod commands_video;
mod clipboard_prompt;
mod context_name;
mod eagle_dev;
mod matrix_probe;
pub(crate) mod popout_probe; pub(crate) mod reader_probe; mod rw_probe; mod state_quiet;
mod rects;
mod search_extra;
mod state;
mod state_video;
use commands::apply_command;
pub(crate) use rects::{
    RectSlots, content_width_probe, drag_ghost_probe, drag_ghost_slot, forget_named_rects_prefix,
    named_rect_probe, named_rects_json, rect_json, rect_probe,
};
use state::{first_quiet_image, write_state_at};
pub(crate) use state::{startup_space, startup_theme};

#[cfg(test)]
mod tests {
    #[test]
    fn agent_settings_round_trip() {
        for alias in ["agent", "cli"] {
            assert_eq!(
                super::settings_tab_name(super::settings_tab(alias).unwrap()),
                "agent"
            );
        }
    }

    #[test]
    fn all_settings_tabs_round_trip_through_devtools_names() {
        use crate::ui::settings_modal::SETTINGS_TABS;
        for tab in SETTINGS_TABS {
            let name = super::settings_tab_name(tab);
            assert_eq!(super::settings_tab(name), Some(tab), "页签别名不可往返: {name}");
        }
    }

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
