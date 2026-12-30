//! Devtools-only probe injection for the three acceptance gaps:
//! reader popout state, external mount dialog state, and AI chat reader probes.
//!
//! 由 `search_extra::inject` 在状态落盘前调用；全部只读现有状态，不改产品行为。

use serde_json::{json, Value};

use crate::AppView;
use crate::ui::quiet_modal::{default_mount_name, preset_hint, preset_title};

fn insert(obj: &mut serde_json::Map<String, Value>, key: &str, value: Value) {
    obj.insert(key.to_string(), value);
}

fn named_rect(named: &Value, key: &str) -> Value {
    named.get(key).cloned().unwrap_or(Value::Null)
}

fn external_mount_json(app: &AppView, named: &Value) -> Value {
    let Some(dialog) = app.quiet.external_mount.as_ref() else {
        return json!({ "open": false });
    };
    let preset = dialog.preset;
    let selected = dialog.selected.as_ref().map(|path| path.display().to_string());
    let resolved = dialog.resolved.as_ref();
    let error = dialog.error;
    let mut rects = serde_json::Map::new();
    if let Some(map) = named.as_object() {
        for (key, value) in map {
            if key.starts_with("mount:") {
                rects.insert(key.clone(), value.clone());
            }
        }
    }
    let candidates: Vec<Value> = dialog
        .candidates
        .iter()
        .map(|candidate| {
            let root = candidate.root.display().to_string();
            let scan_root = candidate.scan_root.display().to_string();
            let selected = dialog.selected.as_deref() == Some(candidate.root.as_path())
                || resolved.is_some_and(|current| current.selected_root == candidate.root);
            let imported = app
                .quiet
                .repos
                .iter()
                .any(|repo| repo.id == crate::ui::quiet_gallery_view::quiet_repo_id(&scan_root));
            json!({
                "name": candidate.name,
                "root": root,
                "scan_root": scan_root,
                "selected": selected,
                "imported": imported,
                "needs_confirmation": candidate.needs_confirmation,
            })
        })
        .collect();
    let manual_selected = resolved.is_some_and(|current| {
        !dialog
            .candidates
            .iter()
            .any(|candidate| candidate.root == current.selected_root)
    });
    json!({
        "open": true,
        "preset": preset.as_str(),
        "preset_kind": preset.repo_kind().as_str(),
        "title": preset_title(preset),
        "hint": preset_hint(preset),
        "discovery_supported": fullfold_core::external_registry::preset_supports_discovery(preset),
        "loading": dialog.loading,
        "discovery_error": dialog.discovery_error.map(|err| err.message()),
        "candidates": candidates,
        "selected": selected,
        "manual_selected": manual_selected,
        "scan_root": resolved.map(|r| r.scan_root.display().to_string()),
        "selected_root": resolved.map(|r| r.selected_root.display().to_string()),
        "resolved": resolved.is_some(),
        "can_submit": resolved.is_some(),
        "error": error.map(|err| format!("{err:?}")),
        "error_message": error.map(|err| err.message()),
        "default_name": resolved.map(|r| default_mount_name(preset, r)),
        "name_focused": dialog.name_focused,
        "readonly_notice": crate::i18n::t("仅只读浏览，不改动原文件"),
        "pending_pick": app.devtools_hub.pending_mount_pick,
        "rects": rects,
    })
}

fn external_mount_rect_keys(named: &Value) -> Vec<(&'static str, &'static str)> {
    let _ = named;
    vec![
        ("mount:dialog", "external_mount_dialog"),
        ("mount:dir", "external_mount_dir"),
        ("mount:choose", "external_mount_choose"),
        ("mount:manual", "external_mount_manual"),
        ("mount:candidate:0", "external_mount_candidate_first"),
        ("mount:name", "external_mount_name"),
        ("mount:cancel", "external_mount_cancel"),
        ("mount:submit", "external_mount_submit"),
        ("mount:close", "external_mount_close"),
        ("mount:error", "external_mount_error"),
        ("qg:offline-retry", "quiet_offline_retry"),
        ("qg:resume-scan", "quiet_resume_scan"),
    ]
}

/// 把三个验收域的新字段注入现有状态 JSON（只增字段，不改既有键语义）。
pub(super) fn inject(mut body: Value, app: &AppView) -> Value {
    let window_id = app.devtools_hub.window_id.unwrap_or(0);
    let named = body.get("named_rects").cloned().unwrap_or_else(|| json!({}));
    let popout = super::popout_probe::state_json(app, window_id);
    let current_window = popout.get("current").cloned().unwrap_or(Value::Null);
    let mount = external_mount_json(app, &named);

    let Some(obj) = body.as_object_mut() else {
        return body;
    };
    insert(obj, "window", current_window);
    insert(obj, "reader_popout", popout);
    insert(obj, "reader_chat", super::reader_probe::reader_chat_json(app, window_id));
    insert(obj, "reader_translation", super::reader_probe::reader_translation_json(app));
    insert(obj, "external_mount", mount);
    insert(obj, "notices_detail", super::reader_probe::notice_cards_json(app));
    insert(obj, "update", super::reader_probe::update_menu_json(app));
    insert(
        obj,
        "reader_citation_copy",
        super::reader_probe::citation_copy_json(),
    );

    if let Some(annotation) = obj.get_mut("reader_annotation").and_then(Value::as_object_mut) {
        if let Some(extra) = super::reader_probe::annotation_extra_json(app).as_object() {
            for (key, value) in extra {
                annotation.insert(key.clone(), value.clone());
            }
        }
    }
    if let Some(quiet) = obj.get_mut("quiet_gallery").and_then(Value::as_object_mut) {
        quiet.insert(
            "offline_notice".into(),
            json!(app.quiet.offline_notice.clone()),
        );
        quiet.insert(
            "scan_skipped_links".into(),
            json!(app.devtools_hub.last_skipped_links),
        );
        quiet.insert("mount_open".into(), json!(app.quiet.external_mount.is_some()));
    }
    if let Some(rects) = obj.get_mut("rects").and_then(Value::as_object_mut) {
        for (named_key, state_key) in external_mount_rect_keys(&named) {
            rects.insert(state_key.into(), named_rect(&named, named_key));
        }
        let translate = super::rects::tile_rect_json(
            &app.navigation.tile_rects,
            "rp:translate",
            app.viewport_w,
            app.viewport_h,
        );
        if let Some(tools) = rects.get_mut("reader_tools").and_then(Value::as_object_mut) {
            tools.insert("rp:translate".into(), translate);
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[::core::prelude::v1::test]
    fn external_mount_rect_mapping_is_unique_and_complete() {
        let pairs = external_mount_rect_keys(&json!({}));
        assert_eq!(pairs.len(), 12);
        let named: HashSet<&str> = pairs.iter().map(|(named, _)| *named).collect();
        let state: HashSet<&str> = pairs.iter().map(|(_, state)| *state).collect();
        assert_eq!(named.len(), pairs.len());
        assert_eq!(state.len(), pairs.len());
        for key in [
            "mount:dialog",
            "mount:choose",
            "mount:manual",
            "mount:candidate:0",
            "mount:name",
            "mount:error",
            "qg:offline-retry",
            "qg:resume-scan",
        ] {
            assert!(named.contains(key), "missing {key}");
        }
    }
}
