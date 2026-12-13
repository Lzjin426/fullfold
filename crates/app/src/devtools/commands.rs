//! Development command execution.

use super::*;

pub(super) fn apply_command(app: &mut AppView, pairs: &[(String, String)], cx: &mut Context<AppView>) -> bool {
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
                if let crate::NavSel::QuietRepo(id) = app.navigation.nav.clone() {
                    app.request_quiet_repo_scan(&id);
                }
                acted = true;
            }
            "quiet_close_preview" => {
                if app.modal.image_preview.is_some() {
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
                                .modal.image_preview
                                .as_ref()
                                .map(|preview| preview.closing)
                                .unwrap_or(false);
                            if closing {
                                app.modal.image_preview = None;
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
