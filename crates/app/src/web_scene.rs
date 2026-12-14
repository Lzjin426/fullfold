//! 网页演示的 URL 初始场景：`?scene=clips|article|colors|settings` 等。
//!
//! 站点嵌入时用链接直达想要的画面（例如首屏给图库、介绍区给剪藏阅读），
//! 自动化验收也用它把界面稳定停在指定状态后再截屏。

use std::cell::RefCell;

use gpui_kit::{Context, Window};

use crate::{AppSpace, AppView, ThemePref};

#[derive(Default, Clone)]
pub(crate) struct Scene {
    pub name: String,
    pub id: Option<String>,
    pub color: Option<String>,
    pub theme: Option<String>,
}

thread_local! {
    static SCENE: RefCell<Option<Scene>> = const { RefCell::new(None) };
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| -> Option<u8> {
                match b {
                    b'0'..=b'9' => Some(b - b'0'),
                    b'a'..=b'f' => Some(b - b'a' + 10),
                    b'A'..=b'F' => Some(b - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) fn parse(query: &str) -> Scene {
    let mut scene = Scene::default();
    for pair in query.trim_start_matches('?').split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        let value = percent_decode(value);
        match key {
            "scene" => scene.name = value,
            "id" => scene.id = Some(value),
            "color" => scene.color = Some(value),
            "theme" => scene.theme = Some(value),
            _ => {}
        }
    }
    scene
}

pub(crate) fn set(scene: Scene) {
    SCENE.with(|slot| *slot.borrow_mut() = Some(scene));
}

/// 在首个查询结果落屏后应用一次场景（与 `FULLFOLD_SHOWCASE_SCENE` 同一切点）。
///
/// 空间/文章类场景延迟到首帧真实布局之后应用：正文图片版位按首次布局的列宽
/// 预留，若在首帧前打开文章会按初始宽度把图片缩得很小。
pub(crate) fn apply_once(app: &mut AppView, window: &mut Window, cx: &mut Context<AppView>) {
    let Some(scene) = SCENE.with(|slot| slot.borrow_mut().take()) else {
        return;
    };
    if let Some(theme) = scene.theme.as_deref() {
        match theme {
            "dark" => app.set_theme_pref(ThemePref::Dark, cx),
            "system" => app.set_theme_pref(ThemePref::System, cx),
            "light" => app.set_theme_pref(ThemePref::Light, cx),
            _ => {}
        }
    }
    cx.spawn_in(
        window,
        async move |this: gpui_kit::WeakEntity<AppView>, cx: &mut gpui_kit::AsyncWindowContext| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(400))
                .await;
            let _ = this.update_in(cx, |app, window, cx| apply(&scene, app, window, cx));
        },
    )
    .detach();
    cx.notify();
}

fn apply(scene: &Scene, app: &mut AppView, window: &mut Window, cx: &mut Context<AppView>) {
    match scene.name.as_str() {
        "clips" => {
            app.set_space(AppSpace::Clips, window, cx);
            app.sync_layout();
        }
        "article" => {
            app.set_space(AppSpace::Clips, window, cx);
            // 正文图片版位按内容列宽预留：先让分栏宽度按剪藏空间重算，
            // 再打开文章，避免按图库的旧列宽把图片预留成窄条。
            app.sync_layout();
            if let Some(id) = scene.id.clone() {
                app.open_clip_in_pane(id, cx);
            }
        }
        "colors" => {
            app.set_space(AppSpace::Gallery, window, cx);
            app.sync_layout();
            if let Some(color) = scene.color.clone() {
                app.navigation.conds.colors = vec![color];
                app.request_query(true);
            }
        }
        "settings" => {
            app.set_space(AppSpace::Clips, window, cx);
            app.sync_layout();
            app.open_settings(crate::ui::settings_modal::SettingsTab::Extension, cx);
        }
        _ => {}
    }
    cx.notify();
}
