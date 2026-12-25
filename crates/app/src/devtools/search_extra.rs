//! 搜索面板调试状态与矩形探针注入（devtools feature 专用）。

use serde_json::{json, Value};

use super::rects::rect_json;

pub(super) fn inject(
    mut body: Value,
    app: &crate::AppView,
    rects: &super::rects::RectSlots,
) -> Value {
    let p = app.navigation.search_panel.as_ref();
    let fields = [
        ("panel_type_tab", json!(p.map(|p| p.type_tab.label().to_string()))),
        ("panel_expanded", json!(p.map(|p| p.v3.expanded))),
        ("panel_preview_open", json!(p.map(|p| p.v3.preview_open))),
        ("panel_filters_open", json!(p.map(|p| p.v3.filters_open))),
        ("panel_source_menu_open", json!(p.map(|p| p.v3.source_menu_open))),
        ("panel_multi_mode", json!(p.map(|p| p.v3.multi_mode))),
        ("panel_checked", json!(p.map(|p| p.v3.checked_ids.len()))),
        ("panel_annotations", json!(p.map(|p| (p.annotation_hits.len(), p.annotation_total)))),
        ("panel_folders", json!(p.map(|p| (p.folder_hits.len(), p.folder_total)))),
        (
            "panel_results_scroll_top",
            json!(p.map(|p| (-p.v3.results_scroll.offset().y.as_f32()).max(0.0))),
        ),
        (
            "panel_results_scroll_raw",
            json!(p.map(|p| p.v3.results_scroll.offset().y.as_f32())),
        ),
        (
            "panel_results_scroll_max",
            json!(p.map(|p| p.v3.results_scroll.max_offset().y.as_f32())),
        ),
        (
            "search_popup_scroll_top",
            json!((-app.devtools_hub.popup_scroll.offset().y.as_f32()).max(0.0)),
        ),
        (
            "search_popup_scroll_max",
            json!(app.devtools_hub.popup_scroll.max_offset().y.as_f32()),
        ),
    ];
    let Some(obj) = body.as_object_mut() else { return body; };
    for (key, value) in fields {
        obj.insert(key.to_string(), value);
    }
    if let Some(r) = obj.get_mut("rects").and_then(Value::as_object_mut) {
        r.insert("search_panel".into(), rect_json(&rects.search_panel));
        r.insert("search_popup".into(), rect_json(&rects.search_popup));
        r.insert("search_filter_btn".into(), rect_json(&rects.search_filter_btn));
        r.insert("search_source_trigger".into(), rect_json(&rects.search_source_trigger));
    }
    super::rw_probe::inject(body, app)
}
