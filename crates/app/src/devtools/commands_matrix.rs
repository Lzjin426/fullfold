//! Devtools-only matrix probes commands: scroll/preview/input-focus helpers.

use gpui_kit::*;
use gpui_kit::component::scroll::ScrollbarHandle;

use super::*;

/// 启动规格 `dialog=` 扩展：移入回收站 / 删除标签（供认可性验收真窗验证）。
pub(super) fn apply_dialog_spec(app: &mut AppView, kind: &str, cx: &mut Context<AppView>) -> bool {
    match kind.to_ascii_lowercase().as_str() {
        "trash" | "confirm-trash" => {
            let ids = app
                .collection
                .selection
                .first()
                .cloned()
                .or_else(|| app.collection.items.first().map(|item| item.id.clone()))
                .into_iter()
                .collect::<Vec<_>>();
            app.open_confirm_trash_dialog(ids, cx);
            true
        }
        "deletetag" | "delete-tag" => {
            if let Some(tag) = app.collection.tags.first() {
                app.open_confirm_delete_tag_dialog(tag.name.clone(), cx);
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

/// 执行矩阵真机脚本专用命令（不改产品行为，全部走现有真实界面入口）。
pub(super) fn apply_matrix_command(
    app: &mut AppView,
    pairs: &[(String, String)],
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> bool {
    let mut acted = false;
    for (key, value) in pairs {
        match key.as_str() {
            // 在同一次窗口更新中清除子控件焦点并经正常窗口根路由派发快捷键。
            "dialog_search_without_focus" if app.modal.dialog.is_some() => {
                let chord = if crate::platform::caps().is_macos { "cmd-k" } else { "ctrl-k" };
                let key = Keystroke::parse(chord).expect("search test shortcut");
                window.defer(cx, move |window, cx| {
                    window.blur(cx);
                    debug_assert!(window.focused(cx).is_none());
                    window.dispatch_keystroke(key, cx);
                });
                acted = true;
            }
            // 列表滚动：相对当前偏移滚动指定逻辑像素，夹在合法内容范围内。
            "scroll_list" => {
                let Ok(dy) = value.trim().parse::<f32>() else { continue };
                if !dy.is_finite() {
                    continue;
                }
                let handle = &app.collection.list_handle;
                let viewport = handle.bounds().size.height.as_f32();
                let content = handle.content_size().height.as_f32();
                let current = -handle.offset().y.as_f32();
                let target = (current + dy).clamp(0.0, (content - viewport).max(0.0));
                app.collection
                    .list_handle
                    .set_offset(point(px(0.), px(-target)));
                touched(app, cx);
                acted = true;
            }
            // 阅读正文滚动：与视频内滚轮同一入口。
            "scroll_reader" => {
                let Ok(dy) = value.trim().parse::<f32>() else { continue };
                if !dy.is_finite() {
                    continue;
                }
                if app.clip_reader.as_ref().and_then(|c| c.tv_state.clone()).is_some() {
                    app.scroll_inline_reader_by(dy, cx);
                    touched(app, cx);
                    acted = true;
                }
            }
            // 侧栏原位新建文件夹输入：真实入口，键盘输入仍由真机注入。
            "inline_folder" => match value.trim().to_ascii_lowercase().as_str() {
                "new" | "open" | "add" | "1" | "true" => {
                    app.start_inline_new_folder(None, window, cx);
                    touched(app, cx);
                    acted = true;
                }
                "cancel" | "close" | "0" | "false" => {
                    app.cancel_inline_folder(cx);
                    touched(app, cx);
                    acted = true;
                }
                _ => {}
            },
            // 顶部内联搜索栏开合并聚焦真实输入框（与快捷键 search.find 同路径）。
            "search_bar" => {
                let action = value.trim().to_ascii_lowercase();
                if matches!(action.as_str(), "clear" | "reset") {
                    app.clear_search(window, cx);
                    touched(app, cx);
                    acted = true;
                    continue;
                }
                let open = match action.as_str() {
                    "open" | "1" | "true" => true,
                    "close" | "0" | "false" => false,
                    "toggle" => !app.navigation.search_open,
                    _ => continue,
                };
                if open {
                    app.navigation.search_open = true;
                    let fh = app.navigation.search.read(cx).focus_handle(cx);
                    fh.focus(window, cx);
                    cx.notify();
                } else {
                    app.dismiss_search_bar(window, cx);
                }
                touched(app, cx);
                acted = true;
            }
            // 关闭右键 / 视频上下文菜单。
            "context_menu" | "menu" => {
                if matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "close" | "none" | "off" | "0" | "false"
                ) {
                    app.close_context_menu();
                    cx.notify();
                    touched(app, cx);
                    acted = true;
                }
            }
            // 选中项预览：`preview=selected` / `selected-detail`；关闭与既有浮层指令共用通知路径。
            "preview" => {
                let mode = value.trim().to_ascii_lowercase();
                if matches!(mode.as_str(), "close" | "0" | "false") {
                    app.close_preview();
                    cx.notify();
                    touched(app, cx);
                    acted = true;
                    continue;
                }
                if !matches!(
                    mode.as_str(),
                    "selected" | "selected-quicklook" | "selected-detail"
                ) {
                    continue;
                }
                let selected = app
                    .collection
                    .selection
                    .first()
                    .and_then(|id| app.collection.items.iter().position(|i| &i.id == id));
                let Some(ix) = selected else { continue };
                if !matches!(
                    app.collection.items[ix].kind,
                    crate::api::ItemKind::Image | crate::api::ItemKind::Video
                ) {
                    continue;
                }
                if mode == "selected-detail" {
                    app.open_detail(ix, cx);
                } else {
                    app.open_preview_with_window(ix, window, cx);
                }
                touched(app, cx);
                acted = true;
            }
            _ => {}
        }
    }
    acted
}

fn touched(app: &mut AppView, cx: &mut Context<AppView>) {
    super::touch_state(app, cx);
}
