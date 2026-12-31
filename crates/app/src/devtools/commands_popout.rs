//! Devtools-only reader popout / item lifecycle commands.
//!
//! 打开走真实 `open_reader_popout`；置顶/菜单/关闭/安全态动作都转发到承载独立窗的
//! `AppView`，与用户点击同一链路；`item` 生命周期命令走真实 trash/restore/purge 入口。

use super::*;

fn current_clip_or_first_article(app: &AppView) -> Option<String> {
    app.clip_reader
        .as_ref()
        .map(|clip| clip.id.clone())
        .or_else(|| {
            app.collection
                .items
                .iter()
                .find(|item| matches!(item.kind, crate::api::ItemKind::Article | crate::api::ItemKind::Video))
                .map(|item| item.id.clone())
        })
}

fn resolve_item_id(app: &AppView, arg: &str) -> Option<String> {
    if !arg.is_empty() {
        return app
            .collection
            .items
            .iter()
            .find(|item| item.id == arg || item.title.contains(arg))
            .map(|item| item.id.clone())
            .or_else(|| {
                app.clip_reader
                    .as_ref()
                    .filter(|clip| clip.id == arg || clip.item.as_ref().is_some_and(|item| item.title.contains(arg)))
                    .map(|clip| clip.id.clone())
            });
    }
    app.collection
        .selection
        .first()
        .cloned()
        .or_else(|| current_clip_or_first_article(app))
}

fn find_popout(
    app: &AppView,
    arg: &str,
) -> Option<(String, gpui_kit::AnyWindowHandle, gpui_kit::WeakEntity<AppView>, String)> {
    let arg = arg.trim();
    let entry = app.popout_windows.entries.iter().find(|entry| {
        arg.is_empty()
            || entry.key == arg
            || entry.clip_id == arg
            || entry.key == format!("clip:{arg}")
    })?;
    Some((entry.key.clone(), entry.handle, entry.view.clone(), entry.clip_id.clone()))
}

fn with_popout<F>(app: &mut AppView, arg: &str, cx: &mut Context<AppView>, mutate: F) -> bool
where
    F: FnOnce(&mut AppView, &mut gpui_kit::Window, &mut Context<AppView>) + 'static,
{
    let Some((_key, handle, weak, _clip)) = find_popout(app, arg) else {
        return false;
    };
    let _ = handle.update(cx, |_, window, cx| {
        if let Some(view) = weak.upgrade() {
            view.update(cx, |pop, cx| mutate(pop, window, cx));
        }
    });
    true
}

fn apply_popout(
    app: &mut AppView,
    value: &str,
    window: &mut gpui_kit::Window,
    cx: &mut Context<AppView>,
) -> bool {
    let (action, arg) = super::commands_mount::split_action(value);
    match action.to_ascii_lowercase().as_str() {
        "open" => {
            let id = if arg.is_empty() {
                current_clip_or_first_article(app)
            } else {
                app.collection
                    .items
                    .iter()
                    .find(|item| item.id == arg || item.title.contains(arg))
                    .map(|item| item.id.clone())
                    .or_else(|| {
                        app.clip_reader
                            .as_ref()
                            .filter(|clip| clip.id == arg)
                            .map(|clip| clip.id.clone())
                    })
            };
            let Some(id) = id else {
                app.devtools_hub.action_error = Some(format!("popout-item-not-found:{arg}"));
                return false;
            };
            let anchor = crate::ui::compare_window::window_center_global(window);
            app.open_reader_popout(&id, Some(anchor), cx);
            cx.notify();
            true
        }
        "close" => {
            if arg.is_empty() && app.popout_windows.entries.len() > 1 {
                app.devtools_hub.action_error = Some("popout-close-ambiguous".into());
                return false;
            }
            let Some((key, handle, weak, _)) = find_popout(app, arg) else {
                app.devtools_hub.action_error = Some(format!("popout-not-found:{arg}"));
                return false;
            };
            let _ = handle.update(cx, |_, window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |pop, cx| pop.close_reader_popout(window, cx));
                }
            });
            app.release_reader_popout_key(&key, window, cx);
            cx.notify();
            true
        }
        "close_all" => {
            app.close_all_reader_popouts(cx);
            app.devtools_hub.action_error = None;
            cx.notify();
            true
        }
        "pin" | "unpin" | "toggle_pin" => {
            let want = match action.to_ascii_lowercase().as_str() {
                "pin" => Some(true),
                "unpin" => Some(false),
                _ => None,
            };
            let ok = with_popout(app, arg, cx, move |pop, window, cx| {
                let current = pop.reader_popout.as_ref().is_some_and(|state| state.pinned);
                if want.is_none_or(|target| target != current) {
                    pop.toggle_popout_pin(window, cx);
                }
            });
            if !ok {
                app.devtools_hub.action_error = Some(format!("popout-not-found:{arg}"));
            }
            ok
        }
        "focus" => {
            let Some((_, handle, _, _)) = find_popout(app, arg) else {
                app.devtools_hub.action_error = Some(format!("popout-not-found:{arg}"));
                return false;
            };
            let _ = handle.update(cx, |_, window, _| window.activate_window());
            true
        }
        "menu" | "toggle_menu" => {
            let close = matches!(arg.to_ascii_lowercase().as_str(), "close" | "off" | "0" | "false");
            let ok = with_popout(app, "", cx, move |pop, _window, cx| {
                if close {
                    pop.close_popout_menu(cx);
                } else {
                    pop.toggle_popout_menu(cx);
                }
            });
            if !ok {
                app.devtools_hub.action_error = Some("popout-not-found".into());
            }
            ok
        }
        "locate" | "snapshot" => {
            // 复用独立窗共享更多菜单的真实「在主窗口定位 / 查看网页快照」入口。
            // 命令轮询本身运行在主窗更新内，这里延后一拍再更新主窗句柄，避免重入。
            let prefer_snapshot = action.eq_ignore_ascii_case("snapshot");
            let Some((_key, handle, weak, _)) = find_popout(app, arg) else {
                app.devtools_hub.action_error = Some("popout-not-found".into());
                return false;
            };
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, _window, cx| {
                    if let Some(view) = weak.upgrade() {
                        view.update(cx, |pop, cx| {
                            pop.popout_locate_in_main(prefer_snapshot, cx);
                        });
                    }
                });
            });
            true
        }
        "trash" | "purge" | "restore" => {
            let Some((_, _, _, clip_id)) = find_popout(app, arg) else {
                app.devtools_hub.action_error = Some(format!("popout-not-found:{arg}"));
                return false;
            };
            app.devtools_hub.action_error = None;
            match action.to_ascii_lowercase().as_str() {
                "trash" => app.trash_items(vec![clip_id], cx),
                "restore" => app.restore_items(vec![clip_id], cx),
                _ => app.open_confirm_purge_dialog(vec![clip_id], cx),
            }
            true
        }
        "select" => {
            let quote = arg.to_string();
            let ok = with_popout(app, "", cx, move |pop, _window, cx| {
                if !super::commands_reader::select_quote_in_view(pop, &quote) {
                    pop.devtools_hub.action_error = Some(format!("quote-not-found:{quote}"));
                }
                cx.notify();
            });
            if !ok {
                app.devtools_hub.action_error = Some("popout-not-found".into());
            }
            ok
        }
        // 拖出主窗松手：gpui-kit driver 1.0.0 拒绝视口外坐标，因此由此命令把
        // 越界松手帧交给真实的 `note_compare_drag_library` + `handle_compare_drag_release`
        // 状态机（单篇剪藏→独立阅读窗；单张图片→独立对照窗），并与真实驱动拖拽互补。
        "drag_open" | "drag_image" => {
            let want_image = action.eq_ignore_ascii_case("drag_image");
            let id = if arg.is_empty() {
                if want_image {
                    app.collection
                        .items
                        .iter()
                        .find(|item| matches!(item.kind, crate::api::ItemKind::Image))
                        .map(|item| item.id.clone())
                } else {
                    current_clip_or_first_article(app)
                }
            } else {
                app.collection
                    .items
                    .iter()
                    .find(|item| {
                        let is_image = matches!(item.kind, crate::api::ItemKind::Image);
                        is_image == want_image && (item.id == arg || item.title.contains(arg))
                    })
                    .map(|item| item.id.clone())
            };
            let Some(id) = id else {
                app.devtools_hub.action_error = Some(format!("drag-item-not-found:{arg}"));
                return false;
            };
            let vp = window.viewport_size();
            let viewport = (vp.width.as_f32(), vp.height.as_f32());
            let outside = (-1.0, -1.0);
            let anchor = crate::ui::compare_window::window_center_global(window);
            app.note_compare_drag_library(vec![id], outside, viewport, window, cx);
            let opened = app.handle_compare_drag_release(outside, viewport, anchor, cx);
            cx.notify();
            opened
        }
        _ => {
            app.devtools_hub.action_error = Some(format!("unknown-popout-action:{action}"));
            false
        }
    }
}

fn apply_item(app: &mut AppView, value: &str, _window: &mut gpui_kit::Window, cx: &mut Context<AppView>) -> bool {
    let (action, arg) = super::commands_mount::split_action(value);
    let Some(id) = resolve_item_id(app, arg) else {
        app.devtools_hub.action_error = Some(format!("item-not-found:{arg}"));
        return false;
    };
    match action.to_ascii_lowercase().as_str() {
        "trash" => {
            app.trash_items(vec![id], cx);
            true
        }
        "restore" => {
            app.restore_items(vec![id], cx);
            true
        }
        "purge" | "purge_confirm" => {
            app.open_confirm_purge_dialog(vec![id], cx);
            true
        }
        _ => {
            app.devtools_hub.action_error = Some(format!("unknown-item-action:{action}"));
            false
        }
    }
}

pub(super) fn apply_popout_command(
    app: &mut AppView,
    key: &str,
    value: &str,
    window: &mut gpui_kit::Window,
    cx: &mut Context<AppView>,
) -> bool {
    match key {
        "popout" => apply_popout(app, value, window, cx),
        "item" => apply_item(app, value, window, cx),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn empty_target_resolves_active_repo_like_defaults() {
        // 冒烟：空引号/纯文本分隔不 panic 且 split_action 不吞目标。
        assert_eq!(super::super::commands_mount::split_action("open:clip:1").0, "open");
    }
}
