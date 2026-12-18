//! Devtools-only helpers for Eagle fields and pairing status.

pub(super) fn insert_eagle_fields(
    app: &crate::AppView,
    obj: &mut serde_json::Map<String, serde_json::Value>,
) {
    obj.insert(
        "eagle_folders".into(),
        serde_json::json!(app.quiet.eagle_folders.as_ref().map(|nav| {
            nav.flatten()
                .into_iter()
                .map(|(depth, scope)| serde_json::json!({
                    "depth": depth,
                    "id": scope.id,
                    "name": scope.name,
                    "path": scope.path,
                }))
                .collect::<Vec<_>>()
        })),
    );
    obj.insert(
        "eagle_folder".into(),
        serde_json::json!(app.quiet.folder_filter.eagle_folder.as_ref().map(|scope| {
            serde_json::json!({"id": scope.id, "name": scope.name, "path": scope.path})
        })),
    );
}

pub(super) fn with_pair_code(
    app: &crate::AppView,
    mut extension_json: serde_json::Value,
) -> serde_json::Value {
    if let Some(handle) = &app.bridge {
        let snap = handle.pair_code();
        if let Some(obj) = extension_json.as_object_mut() {
            obj.insert("pair_code".into(), serde_json::json!(snap.code));
            obj.insert("pair_code_used".into(), serde_json::json!(snap.used));
        }
    }
    extension_json
}

pub(super) fn panel_source_filter(app: &crate::AppView) -> Option<String> {
    app.navigation
        .search_panel
        .as_ref()
        .map(|panel| format!("{:?}", panel.source_filter))
}
