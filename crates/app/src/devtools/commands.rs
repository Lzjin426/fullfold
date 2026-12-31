//! Development command execution.

use super::*;
use fullfold_core::apple_photos::ApplePhotosView;

pub(super) fn apply_command(
    app: &mut AppView,
    pairs: &[(String, String)],
    window: &mut gpui_kit::Window,
    cx: &mut Context<AppView>,
) -> bool {
    let mut acted = super::commands_matrix::apply_matrix_command(app, pairs, window, cx);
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
            // 视觉巡检：钉住某个悬停态（`hover=side:collapse` / `tb:import`），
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
            // 视觉巡检：外部仓库 `+` 菜单浮层开关（`ext_menu=open|close`）。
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
            // 隔离验收：直接挂载本机外部文件夹仓库（与用户在选目录对话框确认后的真实路径一致）。
            "external_folder" => {
                let path = value.trim().to_string();
                if !path.is_empty() {
                    let name = std::path::Path::new(&path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("Folder")
                        .to_string();
                    app.import_external_repo(
                        fullfold_core::config::settings::ExternalRepoKind::Folder,
                        name,
                        path,
                        window,
                        cx,
                    );
                    acted = true;
                }
            }
            // iCloud 照片只读源：挂载 / 授权 / 状态 / 系统设置 / 视图切换（真机隔离验收）。
            "apple" => match value.trim().to_ascii_lowercase().as_str() {
                "mount" | "open" => {
                    app.mount_apple_photos_repo(window, cx);
                    acted = true;
                }
                "connect" | "request" => {
                    app.request_apple_photos_permission(cx);
                    acted = true;
                }
                "status" | "check" => {
                    app.refresh_apple_photos_status(cx);
                    acted = true;
                }
                "settings" => {
                    app.open_apple_photos_settings(cx);
                    acted = true;
                }
                "all" => { app.switch_apple_view(ApplePhotosView::All, cx); acted = true; }
                "favorites" | "fav" => { app.switch_apple_view(ApplePhotosView::Favorites, cx); acted = true; }
                "saver-on" | "saver-off" => {
                    app.set_apple_photos_data_saver(value.trim().eq_ignore_ascii_case("saver-on"), cx);
                    acted = true;
                }
                "retry" => {
                    if let Some(ix) = app.modal.overlay.as_ref().map(|ov| ov.index) {
                        if app.preview_media_is_video(ix) {
                            app.retry_apple_video(cx);
                        } else {
                            app.retry_apple_preview(cx);
                        }
                        acted = true;
                    }
                }
                _ => {}
            },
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
                    app.open_welcome(true); cx.notify();
                    acted = true;
                }
                "close" | "0" | "false" => {
                    app.close_welcome(); cx.notify();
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
            // 独立对照窗：截图脚本驱动打开 / 置顶 / 关闭（走真实界面同一入口）。
            "compare" => match value.to_ascii_lowercase().as_str() {
                "open" => {
                    if let Some(ix) = super::preview_target(app) {
                        let id = app.collection.items[ix].id.clone();
                        let anchor = crate::ui::compare_window::window_center_global(window);
                        app.open_compare_window_gallery(&id, Some(anchor), cx);
                        acted = true;
                    }
                }
                "pin" => {
                    app.set_first_compare_pin(true, cx);
                    acted = true;
                }
                "unpin" => {
                    app.set_first_compare_pin(false, cx);
                    acted = true;
                }
                "toggle_pin" => {
                    app.toggle_first_compare_pin(cx);
                    acted = true;
                }
                "close" => {
                    app.close_all_compare_windows(cx);
                    acted = true;
                }
                _ => {}
            },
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
            // 旁浮边注开合（与顶栏「收起/展开边注」同一归一状态路径）。
            "margin" => {
                if app.clip_reader.is_none() {
                    continue;
                }
                match value.to_ascii_lowercase().as_str() {
                    "collapse" | "collapsed" | "close" | "0" | "false" => {
                        app.set_reader_annotations_visible(false, cx);
                    }
                    "expand" | "expanded" | "open" | "1" | "true" => {
                        app.set_reader_annotations_visible(true, cx);
                    }
                    "toggle" => app.toggle_reader_annotations(cx),
                    _ => continue,
                }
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
                        app.activate_annotation(&hl.id, cx);
                    }
                    "anno_edit" => {
                        app.activate_annotation(&hl.id, cx);
                        app.begin_annotation_note_edit(&hl.id, hl.note.clone(), window, cx);
                    }
                    "anno_peek" => {
                        if let Some(clip) = &mut app.clip_reader {
                            clip.annotations_open = false;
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
                            clip.annotations_open = false;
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
            // 阅读器划词标注开合（与顶栏批注按钮同一归一状态路径）。
            "anno" => {
                if app.clip_reader.is_none() {
                    continue;
                }
                match value.to_ascii_lowercase().as_str() {
                    "open" | "1" | "true" => app.set_reader_annotations_visible(true, cx),
                    "close" | "0" | "false" => app.set_reader_annotations_visible(false, cx),
                    "toggle" => app.toggle_reader_annotations(cx),
                    _ => continue,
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
                let lower = value.to_ascii_lowercase();
                if lower == "action" || lower.starts_with("action:") {
                    let arg = lower.strip_prefix("action").unwrap_or("").trim_start_matches(':').trim();
                    acted |= super::commands_reader::trigger_notice_action(app, arg, window, cx);
                    continue;
                }
                if app.notices.cards.is_empty() { continue; }
                if matches!(lower.as_str(), "dismiss" | "clear" | "close" | "1" | "true") {
                    app.notices.cards.clear(); cx.notify(); acted = true;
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
                "close" | "none" | "off" => { app.close_popup(); cx.notify(); acted = true; }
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
            // 触发一次与窗口回到前台相同的云同步检查（仅本地状态；关闭自动同步时不联网）。
            "cloud_foreground" => {
                app.cloud_sync_on_app_query(cx);
                cx.notify();
                acted = true;
            }
            // 诊断/自动化：直接切换资料库路径（仍走正式切库管线）。
            "cloud_switch_library" => {
                let _ = app.request_library_switch(std::path::PathBuf::from(value.trim()), cx);
                cx.notify();
                acted = true;
            }
            // 打开「设置 → 连接」并展开 Quiet 卡片（截图导出目标与 Quiet 组件）。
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
                    app.request_quiet_repo_refresh(&id);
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
                    app.quiet.scan_cancel = None;
                    app.notices.remove_quiet_scan();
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
                let sentinel = format!("__dev_scan__:{id}");
                app.quiet.phase = crate::ui::quiet_gallery_view::QuietGalleryPhase::Loading;
                // 用哨兵 loaded_repo 丢弃同时触发的真实扫描回包，确保截图期间停在加载态。
                app.quiet.loaded_repo = Some(sentinel.clone());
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
                app.quiet.scan_cancel = Some((
                    sentinel,
                    std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                ));
                app.notices.show_quiet_scan();
                app.quiet.repo_counts.insert(id, 0);
                cx.notify();
                acted = true;
            }
            // 视觉巡检：选中外部仓库第一张图（刷新右侧信息栏，无需真实鼠标抢焦点）。
            "quiet_select" => {
                if let Some(key) = app.quiet.item_key(0) {
                    app.quiet.selection = vec![key.clone()];
                    app.quiet.anchor_rel = Some(key);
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
            "search" | "source" | "tag_filter" | "panel_source" | "eagle_repo" | "repo_remove"
            | "eagle_folder" => acted |= super::commands_external::apply_external_command(app, key, value, window, cx),
            "mount" | "ext_mount" | "ext_repo" | "quiet_picker" | "obsidian_picker" => acted |= super::commands_mount::apply_mount_command(app, key, value, window, cx),
            "popout" | "item" => acted |= super::commands_popout::apply_popout_command(app, key, value, window, cx),
            "select" | "selection_clear" | "translation" | "recapture" => acted |= super::commands_reader::apply_reader_command(app, key, value, window, cx),
            // 统一导出弹窗相关指令已按分组拆到 `commands_export.rs`。
            "export" | "export_target" | "export_folder" | "export_dir" | "export_submit" | "export_highlights" | "imgexp_dir" | "pdf_export" | "pdf_retry" => {
                if super::commands_export::apply_export_command(app, key, value, window, cx) {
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
                            app.open_preview(ix, cx);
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
            // 视觉巡检：通用小弹窗（`dialog=newfolder|close`），与启动规格同一真实路径。
            "dialog" => match value.trim().to_ascii_lowercase().as_str() {
                "newfolder" | "new-folder" => {
                    app.open_new_folder_dialog(None, None, window, cx);
                    acted = true;
                }
                "close" | "cancel" | "off" => {
                    app.cancel_dialog(cx);
                    acted = true;
                }
                "confirm" | "yes" | "ok" => { app.confirm_dialog(cx); acted = true; }
                _ => {}
            },
            // 快捷键页视觉巡检：录制态 / 按键输入 / 单项重置 / 全部恢复默认。
            "shortcut_record" => {
                app.begin_shortcut_recording(value.trim(), window, cx);
                acted = true;
            }
            "shortcut_input" => {
                if let Some(id) = app.window_controls.shortcut_recording.clone() {
                    app.apply_shortcut_wire(&id, value.trim(), cx);
                    acted = true;
                }
            }
            "shortcut_reset" => {
                app.reset_shortcut_command(value.trim(), cx);
                acted = true;
            }
            "shortcut_reset_all" => {
                app.reset_all_shortcuts(cx);
                acted = true;
            }
            // 视频全旅程视觉验收指令已按分组拆到 `commands_video.rs`。
            "video_orb" | "video_demo" | "video_close_guard" | "video_play" | "video_lightbox" | "video_menu" => {
                if super::commands_video::apply_video_command(app, key, value, cx) {
                    acted = true;
                }
            }
            _ => {}
        }
    }
    acted
}
