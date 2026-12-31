//! Devtools-only reader popout observability: cross-window probe registry,
//! per-popout state file, focus/dedup counters and live window lifecycle.
//!
//! 只写状态文件、不改变独立阅读窗产品行为；所有字段由真实窗口渲染/生命周期回填。

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui_kit::*;
use serde_json::{json, Value};

use crate::AppView;

#[derive(Clone)]
pub(crate) struct PopoutProbe {
    pub(crate) key: String,
    pub(crate) clip_id: String,
    pub(crate) title: String,
    pub(crate) pinned: bool,
    pub(crate) safe_state: &'static str,
    pub(crate) menu_open: bool,
    pub(crate) window_id: u64,
    pub(crate) active: bool,
    pub(crate) viewport: (f32, f32),
    pub(crate) bounds: (f32, f32, f32, f32),
    pub(crate) theme: String,
    pub(crate) highlights_count: usize,
    pub(crate) has_snapshot: bool,
    pub(crate) has_url: bool,
    pub(crate) clip_ready: bool,
    pub(crate) clip_kind: Option<&'static str>,
    pub(crate) saved_size: Option<(u32, u32)>,
    pub(crate) last_size: (f32, f32),
}

thread_local! {
    static POPOUTS: RefCell<Vec<PopoutProbe>> = const { RefCell::new(Vec::new()) };
    static LAST_FOCUS_KEY: RefCell<String> = const { RefCell::new(String::new()) };
}

static FOCUS_REQUESTS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn safe_state_name(state: crate::ui::reader_popout::PopoutSafeState) -> &'static str {
    use crate::ui::reader_popout::PopoutSafeState;
    match state {
        PopoutSafeState::Alive => "alive",
        PopoutSafeState::Trashed => "trashed",
        PopoutSafeState::Purged => "purged",
    }
}

/// 记录一次「同篇去重唤前」请求（真实 `focus_existing_reader_popout` 路径）。
pub(crate) fn note_focus_request(key: &str) {
    FOCUS_REQUESTS.fetch_add(1, Ordering::SeqCst);
    LAST_FOCUS_KEY.with(|slot| *slot.borrow_mut() = key.to_string());
}

pub(crate) fn focus_requests() -> u64 {
    FOCUS_REQUESTS.load(Ordering::SeqCst)
}

pub(crate) fn last_focus_key() -> String {
    LAST_FOCUS_KEY.with(|slot| slot.borrow().clone())
}

/// 每次窗口渲染（主窗/独立窗共用）登记窗口 id、活跃态并刷新独立窗探针。
pub(crate) fn note_window(app: &mut AppView, window: &Window) {
    let window_id = window.window_handle().window_id().as_u64();
    app.devtools_hub.window_id = Some(window_id);
    app.devtools_hub.window_active = window.is_window_active();
    if app.reader_popout.is_some() {
        publish(app, window_id, window);
    }
}

/// 从独立窗自身的当前渲染状态发布（或刷新）一条窗口探针。
pub(crate) fn publish(app: &AppView, window_id: u64, window: &Window) {
    let Some(pop) = app.reader_popout.as_ref() else {
        return;
    };
    let vp = window.viewport_size();
    let bounds = window.bounds();
    let item = app.clip_reader.as_ref().and_then(|clip| clip.item.as_ref());
    let title = item
        .map(|it| it.title.clone())
        .or_else(|| {
            app.collection
                .items
                .iter()
                .find(|summary| summary.id == pop.clip_id)
                .map(|summary| summary.title.clone())
        })
        .unwrap_or_default();
    let entry = PopoutProbe {
        key: pop.key.clone(),
        clip_id: pop.clip_id.clone(),
        title,
        pinned: pop.pinned,
        safe_state: safe_state_name(pop.safe_state),
        menu_open: pop.menu_open,
        window_id,
        active: window.is_window_active(),
        viewport: (vp.width.as_f32(), vp.height.as_f32()),
        bounds: (
            bounds.origin.x.as_f32(),
            bounds.origin.y.as_f32(),
            bounds.size.width.as_f32(),
            bounds.size.height.as_f32(),
        ),
        theme: app.theme_pref.as_str().to_string(),
        highlights_count: item.map(|it| it.highlights.len()).unwrap_or(0),
        has_snapshot: app
            .clip_reader
            .as_ref()
            .is_some_and(|clip| clip.snapshot.is_some() || clip.snapshot_available),
        has_url: item
            .and_then(|it| it.source_url.as_deref())
            .is_some_and(|url| !url.trim().is_empty()),
        clip_ready: item.is_some(),
        clip_kind: item.map(|it| match it.kind {
            crate::api::ItemKind::Image => "image",
            crate::api::ItemKind::Article => "article",
            crate::api::ItemKind::Video => "video",
        }),
        saved_size: pop.saved_size,
        last_size: pop.last_size,
    };
    POPOUTS.with(|registry| {
        let mut registry = registry.borrow_mut();
        if let Some(slot) = registry.iter_mut().find(|cur| cur.key == entry.key) {
            *slot = entry;
        } else {
            registry.push(entry);
        }
    });
}

pub(crate) fn forget(key: &str) {
    POPOUTS.with(|registry| registry.borrow_mut().retain(|entry| entry.key != key));
}

pub(crate) fn forget_all() {
    POPOUTS.with(|registry| registry.borrow_mut().clear());
}

pub(crate) fn probe_for(key: &str) -> Option<PopoutProbe> {
    POPOUTS.with(|registry| registry.borrow().iter().find(|entry| entry.key == key).cloned())
}

fn entry_json(entry: &PopoutProbe) -> Value {
    json!({
        "key": entry.key,
        "clip_id": entry.clip_id,
        "title": entry.title,
        "pinned": entry.pinned,
        "safe_state": entry.safe_state,
        "menu_open": entry.menu_open,
        "window_id": entry.window_id,
        "active": entry.active,
        "viewport": { "w": entry.viewport.0, "h": entry.viewport.1 },
        "bounds": {
            "x": entry.bounds.0, "y": entry.bounds.1,
            "w": entry.bounds.2, "h": entry.bounds.3,
        },
        "theme": entry.theme,
        "highlights_count": entry.highlights_count,
        "has_snapshot": entry.has_snapshot,
        "has_url": entry.has_url,
        "clip_ready": entry.clip_ready,
        "clip_kind": entry.clip_kind,
        "saved_size": entry.saved_size.map(|(w, h)| json!([w, h])),
        "last_size": [entry.last_size.0, entry.last_size.1],
    })
}

/// 主窗/独立窗状态文件里统一的 `reader_popout` 字段。
pub(crate) fn state_json(app: &AppView, window_id: u64) -> Value {
    let mut windows: Vec<Value> = POPOUTS.with(|registry| {
        registry.borrow().iter().map(entry_json).collect()
    });
    // 主窗登记表已存在但独立窗还没完成首帧时也给出占位，避免「开了但 count=0」假象。
    if app.reader_popout.is_none() {
        for entry in &app.popout_windows.entries {
            if !windows.iter().any(|value| value["key"] == entry.key.as_str()) {
                let title = app
                    .collection
                    .items
                    .iter()
                    .find(|summary| summary.id == entry.clip_id)
                    .map(|summary| summary.title.clone())
                    .or_else(|| probe_for(&entry.key).map(|probe| probe.title))
                    .unwrap_or_default();
                windows.push(json!({
                    "key": entry.key,
                    "clip_id": entry.clip_id,
                    "title": title,
                    "pinned": false,
                    "safe_state": "alive",
                    "menu_open": false,
                    "window_id": entry.handle.window_id().as_u64(),
                    "active": false,
                    "viewport": Value::Null,
                    "bounds": Value::Null,
                    "theme": app.theme_pref.as_str(),
                    "highlights_count": 0,
                    "has_snapshot": false,
                    "has_url": true,
                    "clip_ready": false,
                    "clip_kind": Value::Null,
                    "saved_size": Value::Null,
                    "last_size": Value::Null,
                }));
            }
        }
    }
    let current = if let Some(pop) = app.reader_popout.as_ref() {
        json!({
            "kind": "popout",
            "window_id": window_id,
            "active": app.devtools_hub.window_active,
            "clip_id": pop.clip_id,
            "key": pop.key,
        })
    } else {
        json!({
            "kind": "main",
            "window_id": window_id,
            "active": app.devtools_hub.window_active,
            "clip_id": app.clip_reader.as_ref().map(|clip| clip.id.clone()),
        })
    };
    let self_json = app.reader_popout.as_ref().map(|pop| {
        let probe = probe_for(&pop.key);
        let item = app.clip_reader.as_ref().and_then(|clip| clip.item.as_ref());
        json!({
            "key": pop.key,
            "clip_id": pop.clip_id,
            "title": item.map(|it| it.title.clone()).unwrap_or_default(),
            "pinned": pop.pinned,
            "safe_state": safe_state_name(pop.safe_state),
            "menu_open": pop.menu_open,
            "last_size": [pop.last_size.0, pop.last_size.1],
            "saved_size": pop.saved_size.map(|(w, h)| json!([w, h])),
            "window_id": window_id,
            "active": app.devtools_hub.window_active,
            "theme": app.theme_pref.as_str(),
            "safe_actions": {
                "restore": pop.safe_state == crate::ui::reader_popout::PopoutSafeState::Trashed,
                "close": true,
            },
            "probe": probe.map(|probe| entry_json(&probe)).unwrap_or(Value::Null),
            "clip_ready": item.is_some(),
        })
    });
    json!({
        "count": windows.len(),
        "windows": windows,
        "self": self_json,
        "current": current,
        "focus_requests": focus_requests(),
        "last_focus_key": last_focus_key(),
    })
}

fn sanitize_component(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' { ch } else { '_' })
        .collect()
}

/// 独立阅读窗自己的状态文件：`<主状态文件名>.popout-<clip>.json`。
pub(crate) fn popout_state_path(base: &Path, clip_id: &str) -> PathBuf {
    let stem = base
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("state");
    base.with_file_name(format!("{stem}.popout-{}.json", sanitize_component(clip_id)))
}

fn base_state_path() -> Option<PathBuf> {
    std::env::var("FULLFOLD_DEVTOOLS_STATE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| super::startup_value("state"))
        .map(PathBuf::from)
}

/// 独立窗启动收尾：派生独立状态文件、发布首帧探针并启动心跳写盘。
pub(crate) fn init_popout_window(app: &mut AppView, window: &mut Window, cx: &mut Context<AppView>) {
    let Some(base) = base_state_path() else {
        return;
    };
    let Some(clip_id) = app.reader_popout.as_ref().map(|pop| pop.clip_id.clone()) else {
        return;
    };
    let path = popout_state_path(&base, &clip_id);
    app.devtools_hub.state_path = Some(path.clone());
    note_window(app, window);
    let probe = super::matrix_probe::snapshot(app, cx);
    super::state::write_state_at(&path, app, "live", "", probe);
    let task = cx.spawn(async move |this, cx| {
        cx.background_executor()
            .timer(Duration::from_millis(320))
            .await;
        let _ = this.update(cx, |app, cx| {
            if let Some(path) = app.devtools_hub.state_path.clone() {
                let probe = super::matrix_probe::snapshot(app, cx);
                super::state::write_state_at(&path, app, "settled", "", probe);
            }
        });
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(260))
                .await;
            let alive = this
                .update(cx, |app, cx| {
                    if let Some(path) = app.devtools_hub.state_path.clone() {
                        let probe = super::matrix_probe::snapshot(app, cx);
                        super::state::write_state_at(&path, app, "settled", "", probe);
                    }
                })
                .is_ok();
            if !alive {
                break;
            }
        }
    });
    task.detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::reader_popout::PopoutSafeState;

    #[::core::prelude::v1::test]
    fn popout_state_path_is_sibling_and_clip_scoped() {
        let base = Path::new("/tmp/fullfold/state.json");
        let one = popout_state_path(base, "cap_rwchat01");
        assert_eq!(one, Path::new("/tmp/fullfold/state.popout-cap_rwchat01.json"));
        assert_eq!(popout_state_path(base, "clip/../x"), Path::new("/tmp/fullfold/state.popout-clip____x.json"));
        assert_ne!(one, popout_state_path(base, "cap_rwchat02"));
    }

    #[::core::prelude::v1::test]
    fn safe_state_names_are_stable() {
        assert_eq!(safe_state_name(PopoutSafeState::Alive), "alive");
        assert_eq!(safe_state_name(PopoutSafeState::Trashed), "trashed");
        assert_eq!(safe_state_name(PopoutSafeState::Purged), "purged");
    }
}
