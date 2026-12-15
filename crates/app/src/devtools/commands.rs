//! Development command execution.

use super::*;
use crate::ui::quiet_modal::ExportTarget;

pub(super) fn apply_command(
    app: &mut AppView,
    pairs: &[(String, String)],
    window: &mut gpui_kit::Window,
    cx: &mut Context<AppView>,
) -> bool {
    let mut acted = false;
    app.devtools_hub.action_error = None;
    for (key, value) in pairs {
        match key.as_str() {
            "move" => {
                let Some(name) = value.strip_prefix("first:") else {
                    continue;
                };
                let folder = app.collection.folders.iter().find(|f| f.name == name).cloned();
                let item = app.collection.items.first().cloned();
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
            // 视觉巡检：钉住某个悬停态（`hover=side:import` / `side:collapse`），
            // 供真窗口截取悬停提示气泡；每次截图后可用 `hover=off` 清空。
            "hover" => {
                let key = value.trim();
                if key.is_empty() || key == "off" || key == "clear" {
                    app.presentation.hover.clear();
                    app.hover_intent.reset();
                    cx.notify();
                    acted = true;
                } else {
                    app.set_hover_target(key, 1.0);
                    app.hover_intent.preview_active(key);
                    cx.notify();
                    acted = true;
                }
            }
            // 视觉巡检：切到已挂载的外部仓库（`repo=SecondBrain` 或 `repo=2`）。
            "repo" => {
                let needle = value.trim();
                let found = app
                    .quiet
                    .repos
                    .iter()
                    .position(|repo| repo.name.eq_ignore_ascii_case(needle))
                    .or_else(|| {
                        needle
                            .parse::<usize>()
                            .ok()
                            .filter(|ix| *ix >= 1)
                            .map(|ix| ix - 1)
                            .filter(|ix| *ix < app.quiet.repos.len())
                    });
                if let Some(ix) = found {
                    let id = app.quiet.repos[ix].id.clone();
                    if app.space != AppSpace::Gallery {
                        app.set_space(AppSpace::Gallery, window, cx);
                    }
                    app.set_nav(crate::NavSel::QuietRepo(id), window, cx);
                    acted = true;
                } else {
                    app.devtools_hub.action_error = Some(format!("repo-not-found:{needle}"));
                }
            }
            // 视觉巡检：外部仓库 `+` 三选一浮层开关（`ext_menu=open|close`）。
            "ext_menu" => {
                let open = matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "open" | "1" | "true" | "show"
                );
                if open {
                    let anchor = app
                        .devtools_hub
                        .rects
                        .sidebar_external_add
                        .get()
                        .map(|[x, y, w, h]| (x + w, y + h));
                    app.open_external_add_menu_at(anchor, cx);
                } else {
                    app.close_popup();
                }
                cx.notify();
                acted = true;
            }
            // 视觉巡检：打开/关闭「接入 Obsidian 仓库」弹窗（自动发现走后台）。
            "obsidian_picker" => {
                if matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "open" | "1" | "true" | "show"
                ) {
                    app.open_obsidian_picker(cx);
                } else {
                    app.close_obsidian_picker();
                }
                cx.notify();
                acted = true;
            }
            // 视觉巡检：驱动全局搜索浮层（面板已由启动规格 `panel=open` 打开）。
            // 查询词 / 范围 / 清空全部走真实面板状态路径，截图脚本无需抢占前台键入。
            "panel_query" => {
                if app.navigation.search_panel.is_some() {
                    app.search_panel_set_query(value, window, cx);
                    acted = true;
                }
            }
            "panel_scope" => {
                if app.navigation.search_panel.is_some() {
                    let scope = match value.to_ascii_lowercase().as_str() {
                        "images" | "image" | "图" => crate::ui::search_panel::PanelScope::Images,
                        "clips" | "clip" | "集" => crate::ui::search_panel::PanelScope::Clips,
                        _ => crate::ui::search_panel::PanelScope::All,
                    };
                    app.set_search_panel_scope(scope, window, cx);
                    acted = true;
                }
            }
            "panel_clear" => {
                if app.navigation.search_panel.is_some() {
                    app.clear_search_panel_query(window, cx);
                    acted = true;
                }
            }
            // 视觉巡检：切空间（`space=gallery|clips`），与侧栏分段同一路径。
            "space" => {
                let next = match value.to_ascii_lowercase().as_str() {
                    "gallery" | "images" | "图像" | "图库" => AppSpace::Gallery,
                    "clips" | "剪藏" => AppSpace::Clips,
                    _ => continue,
                };
                if app.space != next {
                    app.set_space(next, window, cx);
                    acted = true;
                }
            }
            // 视觉巡检：直接置入一枚颜色筛选芯片（`chip_color=#3B82F6`），
            // 与筛选弹窗点色板走同一条条件 → 查询链路。
            "chip_color" => {
                let hex = value.trim();
                if hex.is_empty() {
                    continue;
                }
                app.navigation.conds.colors = vec![hex.to_string()];
                app.request_query(true);
                cx.notify();
                acted = true;
            }
            // 视觉巡检：清空全部筛选条件（含颜色芯片）。
            "chip_clear" => {
                app.navigation.conds = Default::default();
                app.request_query(true);
                cx.notify();
                acted = true;
            }
            // 视觉巡检：信息栏开合（`inspector=open|close|toggle`）。
            "inspector" => match value.to_ascii_lowercase().as_str() {
                "open" | "show" | "shown" => {
                    app.set_inspector_open(true);
                    cx.notify();
                    acted = true;
                }
                "close" | "closed" | "hide" | "hidden" => {
                    app.set_inspector_open(false);
                    cx.notify();
                    acted = true;
                }
                "toggle" => {
                    app.toggle_inspector();
                    cx.notify();
                    acted = true;
                }
                _ => {}
            },
            // 视觉巡检：按条目 ID / 标题打开剪藏（与启动规格 `open=` 同一条路径）。
            "open" => {
                let Some(ix) = super::open_target(app, value) else {
                    app.devtools_hub.action_error = Some(format!("open-not-found:{value}"));
                    continue;
                };
                let item = app.collection.items[ix].clone();
                if app.space == AppSpace::Clips {
                    app.collection.selection = vec![item.id.clone()];
                    app.collection.anchor_ix = Some(ix);
                    app.load_selection();
                    app.open_clip_in_pane(item.id, cx);
                } else {
                    app.select_index(ix, false, cx);
                }
                acted = true;
            }
            // 视觉巡检：侧栏收起/展开（与工具栏展开胶囊、Cmd+\ 同一路径）。
            "sidebar" => {
                let next = match value.to_ascii_lowercase().as_str() {
                    "collapse" | "collapsed" | "close" | "0" | "false" => true,
                    "expand" | "expanded" | "open" | "1" | "true" => false,
                    "toggle" => !app.chrome.sidebar_collapsed,
                    _ => continue,
                };
                if app.chrome.sidebar_collapsed != next {
                    app.set_sidebar_collapsed(next);
                }
                cx.notify();
                acted = true;
            }
            // 视觉巡检：窄窗场景直接改窗口尺寸（`window=1080x800`，逻辑像素）。
            "window" => {
                let Some((w, h)) = value.split_once('x') else {
                    continue;
                };
                let (Ok(w), Ok(h)) = (w.trim().parse::<f32>(), h.trim().parse::<f32>()) else {
                    continue;
                };
                if w < 480.0 || h < 360.0 {
                    continue;
                }
                window.resize(size(px(w), px(h)));
                acted = true;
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
            // 打开纯净阅读页内查找并填入查询词（与 ⌘/Ctrl+F 同一条打开路径），
            // 供真窗口截图核验查找条、计数与两级命中高亮。
            "find" => {
                app.open_reader_find_with_query(value, window, cx);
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
                            app.presentation.quiet_motion_hold.hover =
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
                            app.presentation.quiet_motion_hold.enter =
                                Some((name.to_string(), p.clamp(0.0, 1.0)));
                            cx.notify();
                            acted = true;
                        }
                    }
                }
            }
            "quiet_motion_clear" => {
                app.presentation.quiet_motion_hold = crate::motion::QuietMotionHold::default();
                app.presentation.quiet_hover_tweens.clear();
                app.presentation.quiet_enter = None;
                cx.notify();
                acted = true;
            }
            // 旁浮边注开合（与顶栏「收起/展开边注」同一状态路径）。
            "margin" => {
                let Some(clip) = &mut app.clip_reader else {
                    continue;
                };
                let next = match value.to_ascii_lowercase().as_str() {
                    "collapse" | "collapsed" | "close" | "0" | "false" => true,
                    "expand" | "expanded" | "open" | "1" | "true" => false,
                    "toggle" => !clip.margin_user_collapsed,
                    _ => continue,
                };
                clip.margin_user_collapsed = next;
                app.sync_clip_highlights(cx);
                cx.notify();
                acted = true;
            }
            // 真窗口视觉巡检：激活已有标注打开单行浮条（`anno_pill=<id|1-based>`）。
            "anno_pill" | "anno_edit" | "anno_peek" | "anno_hand_edit" => {
                let Some(clip) = app.clip_reader.as_ref() else {
                    continue;
                };
                let Some(item) = clip.item.as_ref() else {
                    continue;
                };
                let needle = value.trim();
                let target = item
                    .highlights
                    .iter()
                    .find(|hl| hl.id == needle)
                    .or_else(|| {
                        needle
                            .parse::<usize>()
                            .ok()
                            .filter(|ix| *ix >= 1)
                            .and_then(|ix| item.highlights.get(ix - 1))
                    })
                    .cloned();
                let Some(hl) = target else {
                    app.devtools_hub.action_error = Some(format!("highlight-not-found:{needle}"));
                    continue;
                };
                match key.as_str() {
                    "anno_pill" => {
                        app.activate_annotation(&hl.id, None, cx);
                    }
                    "anno_edit" => {
                        app.activate_annotation(&hl.id, None, cx);
                        app.begin_annotation_note_edit(&hl.id, hl.note.clone(), window, cx);
                    }
                    "anno_peek" => {
                        if let Some(clip) = &mut app.clip_reader {
                            clip.margin_user_collapsed = true;
                            clip.hovered_hl_id = Some(hl.id.clone());
                            clip.peek_hl_id = Some(hl.id.clone());
                            clip.active_hl_id = Some(hl.id.clone());
                            clip.active_hl_pill_open = false;
                            clip.editing_hl = None;
                            clip.hl_note_cancel = false;
                        }
                        app.sync_clip_highlights(cx);
                        cx.notify();
                    }
                    "anno_hand_edit" => {
                        if let Some(clip) = &mut app.clip_reader {
                            clip.margin_user_collapsed = true;
                        }
                        app.begin_annotation_note_edit(&hl.id, hl.note.clone(), window, cx);
                    }
                    _ => {}
                }
                acted = true;
            }
            "quit" | "exit" => {
                window.remove_window();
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
            // 小弹窗开关（`popup=filter|more|import|close`），供双语截屏切换浮层。
            "popup" => match value.to_ascii_lowercase().as_str() {
                "filter" | "filters" => {
                    app.open_popup(crate::PopupKind::Filter, false);
                    cx.notify();
                    acted = true;
                }
                "more" | "share" | "reader_more" => {
                    app.open_popup(crate::PopupKind::ReaderMore, false);
                    cx.notify();
                    acted = true;
                }
                "import" | "import_menu" => {
                    app.open_popup(crate::PopupKind::ImportMenu, false);
                    cx.notify();
                    acted = true;
                }
                "close" | "none" | "off" => {
                    app.close_popup();
                    cx.notify();
                    acted = true;
                }
                _ => {}
            },
            // 设置页界面语言下拉开合（`lang_dropdown=open|close|toggle`），截图证据用。
            "lang_dropdown" => {
                let open = match value.to_ascii_lowercase().as_str() {
                    "open" | "1" | "true" => true,
                    "close" | "0" | "false" => false,
                    "toggle" => !app.window_controls.settings_language_open,
                    _ => continue,
                };
                app.window_controls.settings_language_open = open;
                cx.notify();
                acted = true;
            }
            // 打开或关闭设置页签（`seq=<n>;settings=general|reader|advanced|close`）。
            "settings" => {
                if matches!(value.to_ascii_lowercase().as_str(), "close" | "0" | "false") {
                    app.close_settings(window, cx);
                    cx.notify();
                    acted = true;
                } else if let Some(tab) = settings_tab(value) {
                    app.switch_settings_tab(tab, window, cx);
                    acted = true;
                }
            }
            // 阅读器排版浮层开合（`typography=open|close|toggle`）。
            "typography" => {
                if let Some(clip) = &mut app.clip_reader {
                    let next = match value.to_ascii_lowercase().as_str() {
                        "open" | "1" | "true" => true,
                        "close" | "0" | "false" => false,
                        "toggle" => !clip.typography_open,
                        _ => continue,
                    };
                    clip.typography_open = next;
                    cx.notify();
                    acted = true;
                }
            }
            // 信息栏选标签 / 选文件夹小框开合（`tag_picker=open|close`、`folder_picker=open|close`）。
            "tag_picker" => {
                let next = matches!(value.to_ascii_lowercase().as_str(), "open" | "1" | "true");
                app.interaction.tag_picker_open = next;
                if next {
                    app.interaction.folder_picker_open = false;
                }
                cx.notify();
                acted = true;
            }
            "folder_picker" => {
                let next = matches!(value.to_ascii_lowercase().as_str(), "open" | "1" | "true");
                app.interaction.folder_picker_open = next;
                if next {
                    app.interaction.tag_picker_open = false;
                }
                cx.notify();
                acted = true;
            }
            // 打开「设置 → 连接」并展开 Quiet 卡片（截图导出目标与命令行入口）。
            "conn_quiet" => {
                if matches!(
                    value.to_ascii_lowercase().as_str(),
                    "open" | "1" | "true"
                ) {
                    app.open_settings(crate::ui::settings_modal::SettingsTab::Connections, cx);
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
                let root = match &app.quiet.root {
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
                    app.collection.folders
                        .iter()
                        .find(|f| f.name == target)
                        .map(|f| f.id.clone())
                };
                app.import_quiet_image(image.abs_path(&root), folder, cx);
                acted = true;
            }
            // Quiet 图库：打开第一张图片的正式详情页（与双击同一条路径）。
            "quiet_open" => {
                if app.quiet.flat.is_empty() {
                    app.devtools_hub.action_error = Some("no-quiet-images".to_string());
                } else {
                    app.open_quiet_detail(0, cx);
                    acted = true;
                }
            }
            // Quiet 图库：重新扫描（与页头刷新按钮同一路径）。
            "quiet_refresh" => {
                if let crate::NavSel::QuietRepo(id) = app.navigation.nav.clone() {
                    app.request_quiet_repo_scan(&id);
                }
                acted = true;
            }
            // 视觉巡检：外部仓库首次扫描加载态（`quiet_scan=walking|parsing|off`）。
            // 仅用于单次真窗口截图核验扫描进度与 `< >` 零重叠，不写入任何真实仓库。
            "quiet_scan" => {
                let mode = value.trim().to_ascii_lowercase();
                if matches!(mode.as_str(), "off" | "clear" | "0" | "false") {
                    app.quiet.phase = crate::ui::quiet_gallery_view::QuietGalleryPhase::Hidden;
                    app.quiet.scan_progress = None;
                    app.quiet.loaded_repo = None;
                    app.quiet.pending = false;
                    cx.notify();
                    acted = true;
                    continue;
                }
                let Some(repo) = app.quiet.repos.first().cloned() else {
                    app.devtools_hub.action_error = Some("no-quiet-repos".to_string());
                    continue;
                };
                let id = repo.id.clone();
                if !matches!(&app.navigation.nav, crate::NavSel::QuietRepo(cur) if cur == &id) {
                    if app.space != AppSpace::Gallery {
                        app.set_space(AppSpace::Gallery, window, cx);
                    }
                    app.set_nav(crate::NavSel::QuietRepo(id.clone()), window, cx);
                }
                let parsing = mode == "parsing";
                app.quiet.phase = crate::ui::quiet_gallery_view::QuietGalleryPhase::Loading;
                // 用哨兵 loaded_repo 丢弃同时触发的真实扫描回包，确保截图期间停在加载态。
                app.quiet.loaded_repo = Some(format!("__dev_scan__:{id}"));
                app.quiet.root = Some(PathBuf::from(&repo.path));
                app.quiet.scan_progress = Some(fullfold_core::quiet_gallery::ScanProgress {
                    phase: if parsing {
                        fullfold_core::quiet_gallery::ScanPhase::ParsingDocs
                    } else {
                        fullfold_core::quiet_gallery::ScanPhase::Walking
                    },
                    images: 0,
                    docs_done: 0,
                    docs_total: if parsing { 12 } else { 0 },
                });
                app.quiet.pending = true;
                app.quiet.scan_cancel = None;
                app.quiet.repo_counts.insert(id, 0);
                cx.notify();
                acted = true;
            }
            // 视觉巡检：选中外部仓库第一张图（刷新右侧信息栏，无需真实鼠标抢焦点）。
            "quiet_select" => {
                if let Some(image) = app.quiet.flat.first() {
                    let rel = image.rel.clone();
                    app.quiet.selection = vec![rel.clone()];
                    app.quiet.anchor_rel = Some(rel);
                    cx.notify();
                }
                acted = true;
            }
            "quiet_close_preview" => {
                if app.modal.overlay.is_some() {
                    app.close_preview();
                    acted = true;
                }
            }
            // 视觉巡检：直接打开统一导出弹窗并预设目标（`export=obsidian|quiet`），
            // 用于截取弹窗顶部与仓库下拉里的目标图标；取当前选中条目或首条。
            "export" => {
                let ids = if app.collection.selection.is_empty() {
                    app.collection
                        .items
                        .first()
                        .map(|item| vec![item.id.clone()])
                        .unwrap_or_default()
                } else {
                    app.collection.selection.clone()
                };
                if !ids.is_empty() {
                    match value.trim().to_ascii_lowercase().as_str() {
                        "obsidian" | "ob" => {
                            app.open_obsidian_export_dialog(ids, window, cx);
                            acted = true;
                        }
                        "quiet" => {
                            app.open_quiet_export_dialog(ids, window, cx);
                            acted = true;
                        }
                        "close" | "off" | "0" | "false" => {
                            app.close_quiet_export_dialog();
                            cx.notify();
                            acted = true;
                        }
                        _ => {}
                    }
                }
            }
            // 统一导出弹窗验证：`export_target=obsidian|quiet` 走真实目标切换路径。
            "export_target" => {
                if let Some(target) = ExportTarget::from_str(value) {
                    app.switch_export_target(target, cx);
                    acted = true;
                }
            }
            // 统一导出弹窗验证：`export_folder=open|close|toggle` 展开当前目标的存放目录浮层。
            "export_folder" => {
                let Some(q) = &mut app.quiet_integration.quiet_dialog else {
                    continue;
                };
                let current = match q.target {
                    ExportTarget::Quiet => q.folder_picker_open,
                    ExportTarget::Obsidian => q.obsidian.folder_picker_open,
                };
                let want = match value.trim().to_ascii_lowercase().as_str() {
                    "open" | "1" | "true" => Some(true),
                    "close" | "0" | "false" => Some(false),
                    "toggle" => Some(!current),
                    _ => None,
                };
                let Some(want) = want else {
                    continue;
                };
                match q.target {
                    ExportTarget::Quiet => {
                        q.folder_picker_open = want;
                        q.lib_menu_open = false;
                        if !want {
                            q.new_folder_input = None;
                            q.creating_folder = false;
                        }
                    }
                    ExportTarget::Obsidian => {
                        q.obsidian.folder_picker_open = want;
                        q.obsidian.vault_menu_open = false;
                        if !want {
                            q.obsidian.new_folder_input = None;
                            q.obsidian.creating_folder = false;
                        }
                    }
                }
                cx.notify();
                acted = true;
            }
            // 统一导出弹窗验证：`export_submit=1` 走真实提交入口（隔离环境可关掉打开后）。
            "export_submit" => {
                if matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                ) && app.quiet_integration.quiet_dialog.is_some()
                {
                    if let Some(q) = &mut app.quiet_integration.quiet_dialog {
                        q.open_after = false;
                    }
                    app.submit_active_export(window, cx);
                    acted = true;
                }
            }
            // 预览层切换验证：`preview=quicklook|detail|close`（作用于第一张图片）。
            "preview" => {
                match value.to_ascii_lowercase().as_str() {
                    "close" => {
                        app.close_preview();
                        acted = true;
                    }
                    "quicklook" | "quick" | "space" => {
                        if let Some(ix) = super::preview_target(app) {
                            app.open_preview(ix);
                            cx.notify();
                            acted = true;
                        }
                    }
                    "detail" => {
                        if let Some(ix) = super::preview_target(app) {
                            app.open_detail(ix, cx);
                            acted = true;
                        }
                    }
                    _ => {}
                }
            }
            // 阅读器插图单图灯箱：`imagepreview=reader` 打开当前剪藏正文第一张内联图。
            "imagepreview" => {
                let target = app.clip_reader.as_ref().and_then(|clip| {
                    let item = clip.item.as_ref()?;
                    let dir = clip.dir.as_ref()?;
                    let first = item.inline_images.first()?;
                    let path = crate::reader_frames::safe_local_join(dir, &first.path)?;
                    Some((path, first.path.clone()))
                });
                if let Some((path, dest)) = target {
                    if let Some(clip) = &mut app.clip_reader {
                        clip.view_mode = crate::ui::reader_pane::ReaderViewMode::Clean;
                    }
                    app.open_clean_image_preview(path, &dest, cx);
                    acted = true;
                }
            }
            // 缩放手势验证：`zoom=in|out|reset|double|fit`、`wheel=<dy>[:zoom]`、
            // `pinch=<delta>`、`pan=<dx>:<dy>`；作用于当前打开的预览层（快看/详情优先，否则单图灯箱）。
            "zoom" | "wheel" | "pinch" | "pan" => {
                if app.apply_zoom_command(key.as_str(), value) {
                    cx.notify();
                    acted = true;
                }
            }
            // 视频全旅程视觉验收指令（仅 devtools 编译，绝不进正式版）。
            "video_orb" => {
                let now = web_time::Instant::now();
                match value.trim().to_ascii_lowercase().as_str() {
                    "active" | "open" | "demo" => {
                        app.video.orb.clear();
                        let id1 = app.collection.items.first().map(|i| i.id.clone()).unwrap_or_else(|| "cap_v1".into());
                        let id2 = app.collection.items.get(1).map(|i| i.id.clone()).unwrap_or_else(|| id1.clone());
                        app.video.orb.start_task(id1.clone(), "v1".into(), "极简桌面动效实录.mp4".into(), true, Some(22_020_096), now);
                        app.video.orb.update_progress(&id1, "v1", "download", 14_533_263, Some(22_020_096), Some(7_130_316), now);
                        app.video.orb.start_task(id2.clone(), "v2".into(), "触控板手势录屏.mp4".into(), false, Some(15_728_640), now);
                        app.video.orb.update_progress(&id2, "v2", "download", 5_505_024, Some(15_728_640), Some(4_718_592), now);
                        app.video.orb.pinned_open = true;
                        cx.notify();
                        acted = true;
                    }
                    "done" => {
                        let id1 = app.collection.items.first().map(|i| i.id.clone()).unwrap_or_else(|| "cap_v1".into());
                        app.video.orb.clear();
                        app.video.orb.start_task(id1.clone(), "v1".into(), "极简桌面动效实录.mp4".into(), true, Some(22_020_096), now);
                        app.video.orb.mark_done(&id1, "v1", "v1", 22_020_096, true, now);
                        app.video.orb.pinned_open = false;
                        cx.notify();
                        acted = true;
                    }
                    "clear" | "off" => {
                        app.video.orb.clear();
                        cx.notify();
                        acted = true;
                    }
                    _ => {}
                }
            }
            "video_close_guard" => {
                match value.trim().to_ascii_lowercase().as_str() {
                    "open" | "1" | "true" => {
                        app.video.close_guard_count = 2;
                        app.open_video_close_guard(cx);
                        acted = true;
                    }
                    "close" | "0" | "false" => {
                        app.dismiss_video_close_guard(cx);
                        acted = true;
                    }
                    _ => {}
                }
            }
            "video_play" => {
                if let Some(clip) = app.clip_reader.as_ref()
                    && let Some(item) = clip.item.as_ref()
                {
                    let vid = if value.trim().is_empty() || value == "first" {
                        item.effective_videos().first().map(|v| v.id.clone()).unwrap_or_else(|| "v0".into())
                    } else {
                        value.trim().to_string()
                    };
                    app.activate_inline_video(item.id.clone(), vid, cx);
                    acted = true;
                }
            }
            "video_lightbox" => {
                match value.trim().to_ascii_lowercase().as_str() {
                    "open" | "1" | "true" => {
                        if let Some(clip) = app.clip_reader.as_ref()
                            && let Some(item) = clip.item.as_ref()
                            && let Some(v) = item.effective_videos().first()
                        {
                            app.open_video_lightbox(item.id.clone(), v.id.clone(), None, cx);
                            acted = true;
                        }
                    }
                    "close" | "0" | "false" => {
                        app.close_video_lightbox(None, cx);
                        acted = true;
                    }
                    _ => {}
                }
            }
            "video_pip" => {
                match value.trim().to_ascii_lowercase().as_str() {
                    "open" | "1" | "true" => {
                        if let Some(clip) = app.clip_reader.as_ref()
                            && let Some(item) = clip.item.as_ref()
                            && let Some(v) = item.effective_videos().first()
                        {
                            app.open_video_pip(item.id.clone(), v.id.clone(), None, true, window, cx);
                            acted = true;
                        }
                    }
                    "close" | "0" | "false" => {
                        #[cfg(not(target_family = "wasm"))]
                        app.close_video_pip_window(cx);
                        acted = true;
                    }
                    _ => {}
                }
            }
            "video_menu" => {
                if let Some(clip) = app.clip_reader.as_ref()
                    && let Some(item) = clip.item.as_ref()
                    && let Some(v) = item.effective_videos().first()
                {
                    let pos = point(px((app.viewport_w * 0.62).max(480.0)), px(260.0));
                    app.open_inline_video_context_menu(item.id.clone(), v.id.clone(), true, pos, cx);
                    acted = true;
                }
            }
            _ => {}
        }
    }
    acted
}
