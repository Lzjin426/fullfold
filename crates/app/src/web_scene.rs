//! 网页演示的 URL 初始场景：`?scene=clips|article|colors|settings` 等。
//!
//! 站点嵌入时用链接直达想要的画面（例如首屏给图库、介绍区给剪藏阅读），
//! 自动化验收也用它把界面稳定停在指定状态后再截屏。

use std::cell::{Cell, RefCell};

use gpui_kit::{Context, Window};

use crate::{AppSpace, AppView, ThemePref, ViewMode};

#[derive(Default, Clone)]
pub(crate) struct Scene {
    pub name: String,
    pub id: Option<String>,
    pub color: Option<String>,
    pub theme: Option<String>,
    pub snapshot: bool,
}

thread_local! {
    static SCENE: RefCell<Option<Scene>> = const { RefCell::new(None) };
    /// `?layoutProbe=1`：把当前瀑布流布局状态写到 `window.__fullfoldLayoutProbe`，供 e2e 断言。
    static LAYOUT_PROBE: Cell<bool> = const { Cell::new(false) };
    static LAYOUT_PROBE_LAST: RefCell<String> = const { RefCell::new(String::new()) };
}

pub(crate) fn set_layout_probe(on: bool) {
    LAYOUT_PROBE.with(|flag| flag.set(on));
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
            "snapshot" => scene.snapshot = value == "1" || value == "true",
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
            if scene.snapshot {
                // 文章异步装载完成后切到「网页快照」；网页端没有内嵌 WebView 时
                // 阅读器会展示浏览器新标签页降级，而不是停在校验前的空态。
                cx.spawn_in(
                    window,
                    async move |this: gpui_kit::WeakEntity<AppView>,
                                cx: &mut gpui_kit::AsyncWindowContext| {
                        for _ in 0..30 {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(200))
                                .await;
                            let ready = this
                                .update_in(cx, |app, _window, cx| {
                                    let loaded = app
                                        .clip_reader
                                        .as_ref()
                                        .is_some_and(|clip| clip.snapshot.is_some());
                                    if loaded {
                                        app.set_reader_view_mode(
                                            crate::ui::reader_pane::ReaderViewMode::Snapshot,
                                            cx,
                                        );
                                    }
                                    loaded
                                })
                                .unwrap_or(false);
                            if ready {
                                break;
                            }
                        }
                    },
                )
                .detach();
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

/// 把当前瀑布流布局状态写到页面全局，供 `web_demo_e2e.mjs` 做确定性断言。
/// 只在 `?layoutProbe=1` 时启用；内容不变时跳过 DOM 写入。
pub(crate) fn publish_layout_probe(app: &AppView) {
    if !LAYOUT_PROBE.with(Cell::get) {
        return;
    }
    let Some(window) = web_sys::window() else {
        return;
    };
    let text = layout_probe(app).to_string();
    let changed = LAYOUT_PROBE_LAST.with(|last| {
        if *last.borrow() == text {
            false
        } else {
            *last.borrow_mut() = text.clone();
            true
        }
    });
    if changed {
        let _ = js_sys::Reflect::set(
            &*window,
            &wasm_bindgen::JsValue::from_str("__fullfoldLayoutProbe"),
            &wasm_bindgen::JsValue::from_str(&text),
        );
    }
}

fn layout_probe(app: &AppView) -> serde_json::Value {
    let band = crate::MASONRY_BAND;
    let scroll_y = (-app.collection.list_handle.offset().y.as_f32()).max(0.0);
    let viewport_h = app.collection.list_handle.bounds().size.height.as_f32();
    let waterfall = app.navigation.view_mode == ViewMode::Waterfall;
    let first = if waterfall {
        (scroll_y / band).floor().max(0.0) as usize
    } else {
        0
    };
    let cols = app.collection.cols.max(1);
    let gap = crate::GRID_GAP;
    let tile_w = app.collection.tile_w;
    let top_h = crate::TOP_SAFE_H + app.top_banner_extra();
    let last_rendered =
        first + ((viewport_h.max(0.0) / band).ceil() as usize).max(1) + 2;

    let column_tops: Vec<Option<f32>> = (0..cols)
        .map(|col| {
            let x = col as f32 * (tile_w + gap);
            app.collection
                .mason
                .iter()
                .find(|card| (card.x - x).abs() < 0.5)
                .map(|card| card.y)
        })
        .collect();

    let mut crossing = Vec::new();
    let mut visible_cards = 0usize;
    let mut top_gap = f32::INFINITY;
    for card in app.collection.mason.iter() {
        let owner = crate::masonry::owner_band(card.y, card.h, first);
        let intersects = card.y < scroll_y + viewport_h.max(1.0) && card.y + card.h > scroll_y;
        if intersects
            && let Some(owner_ix) = owner
            && owner_ix <= last_rendered
        {
            visible_cards += 1;
            top_gap = top_gap.min((card.y - scroll_y).max(0.0));
        }
        if first > 0 {
            let boundary = first as f32 * band;
            if card.y < boundary && card.y + card.h > boundary {
                crossing.push(serde_json::json!({
                    "ix": card.ix,
                    "y": card.y,
                    "h": card.h,
                    "owner": owner,
                    "render_top": owner.map(|owner| card.y - owner as f32 * band),
                    "visible": owner.is_some_and(|owner| owner <= last_rendered),
                }));
            }
        }
    }

    serde_json::json!({
        "space": if app.space == AppSpace::Gallery { "gallery" } else { "clips" },
        "mode": match app.navigation.view_mode {
            ViewMode::Waterfall => "waterfall",
            ViewMode::Rows => "rows",
            ViewMode::List => "list",
        },
        "scroll_y": scroll_y,
        "viewport_h": viewport_h,
        "cols": cols,
        "tile_w": tile_w,
        "top_safe_h": top_h,
        "band": band,
        "first_visible_band": first,
        "column_tops": column_tops,
        "crossing": crossing,
        "visible_cards": visible_cards,
        "top_gap": if top_gap.is_finite() { top_gap } else { 0.0 },
        "rows": app.collection.rows.len(),
    })
}
