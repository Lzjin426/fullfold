//! 仅开发/测试特性编译的轻量自动化接口。
//!
//! 通过 `FULLFOLD_DEVTOOLS` 环境变量驱动窗口空间、主题、打开指定文章与菜单，
//! 并可把当前状态写到 `FULLFOLD_DEVTOOLS_STATE` 指定文件，供截图/回归脚本核验。
//! 默认构建不启用 `devtools` feature，本模块完全不编入二进制。
//!
//! 示例：
//! `FULLFOLD_DEVTOOLS="space=clips;theme=dark;open=first;popup=more;state=<temp>/fullfold-state.json"`

use std::path::Path;
use std::time::Duration;

use crate::{AppSpace, AppView, PopupKind, ThemePref};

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

/// 列表就绪后执行打开文章 / 打开菜单 / 落盘状态；只执行一次。
pub(crate) fn apply_after_list(
    app: &mut AppView,
    _window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::Context<AppView>,
) {
    let Ok(spec) = std::env::var("FULLFOLD_DEVTOOLS") else {
        return;
    };
    static APPLIED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if APPLIED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }

    if let Some(target) = value(&spec, "open") {
        if let Some(ix) = open_target(app, &target) {
            let item = app.items[ix].clone();
            if app.space == AppSpace::Clips {
                app.selection = vec![item.id.clone()];
                app.anchor_ix = Some(ix);
                app.load_selection();
                app.open_clip_in_pane(item.id.clone(), cx);
            } else {
                app.select_index(ix, false, cx);
            }
            if let Some(state) = value(&spec, "state").or_else(|| {
                std::env::var("FULLFOLD_DEVTOOLS_STATE")
                    .ok()
                    .filter(|v| !v.trim().is_empty())
            }) {
                // 文章正文由后台线程异步载入，延迟落盘才能核验 reader_article / 高亮数。
                let path = Path::new(&state).to_path_buf();
                let opened = item.id.clone();
                let task = cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(1500))
                        .await;
                    let _ = this.update(cx, |app, _| write_state(&path, app, &opened));
                });
                task.detach();
            }
        }
    } else if let Some(state) = value(&spec, "state") {
        write_state(Path::new(&state), app, "");
    }

    if let Some(popup) = value(&spec, "popup") {
        let kind = match popup.to_ascii_lowercase().as_str() {
            "more" | "reader_more" => Some(PopupKind::ReaderMore),
            "share" | "export" | "reader_share" => Some(PopupKind::ReaderShare),
            _ => None,
        };
        if let Some(kind) = kind {
            let delay = value(&spec, "delay_ms")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(700);
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let _ = this.update(cx, |app, cx| {
                    app.open_popup(kind, false);
                    cx.notify();
                });
            });
            task.detach();
        }
    }
}

fn write_state(path: &Path, app: &AppView, opened: &str) {
    let body = serde_json::json!({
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
    });
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(
        path,
        serde_json::to_vec_pretty(&body).unwrap_or_default(),
    );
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
}
