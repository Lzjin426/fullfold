//! 仅开发/测试特性编译的轻量自动化接口。
//!
//! 通过 `FULLFOLD_DEVTOOLS` 环境变量驱动空间、主题、筛选、打开文章/预览/菜单，
//! 并可把当前状态写到 `FULLFOLD_DEVTOOLS_STATE` 指定文件，供截图/回归脚本核验。
//! 默认构建不启用 `devtools` feature，本模块完全不编入二进制。
//!
//! 规格格式为 `key=value;key=value`，未知键与空值一律忽略：
//! - `space=clips|gallery`、`theme=light|dark|system`：启动首帧生效；
//! - `open=first|<id|标题片段>`：打开文章或选中条目；
//! - `filter=all|images|videos`：图库内容类型筛选；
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
//! 示例：
//! `FULLFOLD_DEVTOOLS="space=gallery;open=first;overlay=quicklook;state=<temp>/fullfold-state.json"`

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::{point, px};

use crate::api::ItemKind;
use crate::{AppSpace, AppView, ContextMenu, ContextMenuKind, PopupKind, PreviewMode, ThemePref};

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

/// 第一条可全屏预览的素材（图片 / 视频）；文章不能进快看或内嵌详情。
fn preview_target(app: &AppView) -> Option<usize> {
    app.items
        .iter()
        .position(|item| matches!(item.kind, ItemKind::Image | ItemKind::Video))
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

fn apply_media_filter(app: &mut AppView, filter: &str, cx: &mut gpui_kit::Context<AppView>) {
    let next = match filter.to_ascii_lowercase().as_str() {
        "all" | "none" | "any" => None,
        "images" | "image" | "photo" => Some(ItemKind::Image),
        "videos" | "video" => Some(ItemKind::Video),
        _ => return,
    };
    if app.media_kind_filter == next {
        return;
    }
    app.media_kind_filter = next;
    app.request_query(true);
    app.hist_push();
    app.restart_view_fade();
    cx.notify();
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

    if let Some(filter) = value(&spec, "filter") {
        apply_media_filter(app, &filter, cx);
    }

    let mut opened = String::new();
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

    let state = value(&spec, "state").or_else(|| {
        std::env::var("FULLFOLD_DEVTOOLS_STATE")
            .ok()
            .filter(|v| !v.trim().is_empty())
    });
    if let Some(state) = state {
        let path = PathBuf::from(state);
        write_state(&path, app, &opened, "applied");
        let delay = value(&spec, "state_delay_ms")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(1500);
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay))
                .await;
            let _ = this.update(cx, |app, _| write_state(&path, app, &opened, "settled"));
        });
        task.detach();
    }
}

fn context_menu_name(menu: &ContextMenu) -> &'static str {
    match &menu.kind {
        ContextMenuKind::Item(_) => "item",
        ContextMenuKind::Folder { .. } => "folder",
        ContextMenuKind::Tag(_) => "tag",
        ContextMenuKind::TrashNav => "trash",
    }
}

fn write_state(path: &Path, app: &AppView, opened: &str, phase: &str) {
    let overlay = app.overlay.as_ref();
    let body = serde_json::json!({
        "phase": phase,
        "pid": std::process::id(),
        "version": env!("CARGO_PKG_VERSION"),
        "space": app.space.as_str(),
        "theme": app.theme_pref.as_str(),
        "total": app.total,
        "opened": opened,
        "clip_reader": app.clip_reader.as_ref().map(|c| c.id.clone()),
        "reader_article": app
            .clip_reader
            .as_ref()
            .and_then(|c| c.item.as_ref())
            .map(|i| i.kind == crate::api::ItemKind::Article),
        "reader_ready": app
            .clip_reader
            .as_ref()
            .and_then(|c| c.item.as_ref())
            .is_some(),
        "selection": app.selection.len(),
        "overlay": overlay.map(|o| match o.mode {
            PreviewMode::QuickLook => "quicklook",
            PreviewMode::Detail => "detail",
            PreviewMode::StandaloneVideo => "video",
        }),
        "overlay_item": overlay.and_then(|o| o.item_id.clone()),
        "popup": app.popup.map(popup_name),
        "context_menu": app.context_menu.as_ref().map(context_menu_name),
        "inspector_open": !app.inspector_state.collapsed(),
        "media_filter": app.media_kind_filter.map(|kind| match kind {
            ItemKind::Image => "images",
            ItemKind::Video => "videos",
            ItemKind::Article => "articles",
        }),
        "view_mode": app.view_mode.as_str(),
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
