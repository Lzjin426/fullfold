//! 自动化交叉矩阵探针（devtools 专用）：缓存保护淘汰计数、滚动恢复偏移、
//! 输入焦点与文本快照，供 tools/harness/matrix.py 做机器断言。
use gpui_kit::Context;
use gpui_kit::component::scroll::ScrollbarHandle;
use serde_json::{json, Value};

use crate::AppView;

fn dialog_kind_label(kind: &crate::state::DialogKind) -> &'static str {
    use crate::state::DialogKind;
    match kind {
        DialogKind::NewFolder { .. } => "new_folder",
        DialogKind::ConfirmDeleteTag { .. } => "confirm_delete_tag",
        DialogKind::RenameFolder { .. } => "rename_folder",
        DialogKind::ConfirmDeleteFolder { .. } => "confirm_delete_folder",
        DialogKind::ConfirmTrash { .. } => "confirm_trash",
        DialogKind::ConfirmEmptyTrash { .. } => "confirm_empty_trash",
        DialogKind::ConfirmPurge { .. } => "confirm_purge",
        DialogKind::AdoptRestoreImage { .. } => "adopt_restore_image",
        DialogKind::AdoptSaveCopy { .. } => "adopt_save_copy",
    }
}

pub(super) fn snapshot(app: &AppView, cx: &mut Context<AppView>) -> Value {
    let cache = &app.library;
    let image_cache = cache.image_cache.read(cx).debug_metrics();
    let reader_cache = cache.reader_image_cache.read(cx).debug_metrics();
    let list = &app.collection.list_handle;
    let list_top = (-list.offset().y.as_f32()).max(0.0);
    let scroll_memory: serde_json::Map<String, Value> = app
        .collection
        .scroll_memory
        .iter()
        .map(|((space, nav), y)| (format!("{}:{}", space.as_str(), nav), json!(y)))
        .collect();
    let dialog = app.modal.dialog.as_ref().map(|d| {
        json!({
            "kind": dialog_kind_label(&d.kind),
            "input_focused": d.input_focused,
            "input_text": d
                .input
                .as_ref()
                .map(|i| i.read(cx).value().to_string())
                .unwrap_or_default(),
            "busy": d.busy,
            "confirm_selected": d.confirm_selected,
            "error": d.error,
        })
    });
    let inline_folder = app.navigation.inline_folder.as_ref().map(|e| {
        json!({
            "text": e.input.read(cx).value().to_string(),
            "submitted_empty": e.submitted_empty,
        })
    });
    let reader_find = app.clip_reader.as_ref().map(|c| {
        json!({
            "open": c.find.open,
            "focused": c.find.focused,
            "query": c.find.run.query,
            "count": c.find.run.total(),
        })
    });
    let editing_annotation = app.clip_reader.as_ref().and_then(|c| {
        c.editing_hl.as_ref().map(|(id, input, _)| {
            json!({
                "id": id,
                "text": input.read(cx).value().to_string(),
            })
        })
    });
    let note_editor = app.media_notes.editor.as_ref().map(|e| {
        json!({
            "target": format!("{:?}", e.target),
            "text": e.input.read(cx).value().to_string(),
        })
    });
    json!({
        "cache": { "image": image_cache, "reader": reader_cache },
        "scroll": {
            "list_top": list_top,
            "list_viewport_h": list.bounds().size.height.as_f32(),
            "list_content_h": list.content_size().height.as_f32(),
            "list_pending_restore": app.collection.pending_scroll_restore,
            "list_reset_pending": app.collection.reset_scroll_pending,
            "pending_reveal": app.collection.pending_reveal.as_ref().map(|r| {
                json!({ "id": r.id, "library_generation": r.library_generation })
            }),
            "list_memory": scroll_memory,
            "quiet_top": app.quiet.scroll_top(),
            "quiet_pending_y": app.quiet.pending_scroll_y,
            "reader_top": app.clip_reader.as_ref().and_then(|c| c.last_scroll_top),
            "restore": app.devtools_hub.scroll_restore.map(|(target, first_top)| {
                json!({ "target": target, "first_top": first_top })
            }),
        },
        "render": {
            "glass": crate::palette::glass_enabled(),
            "translucent_glass": crate::palette::translucent_glass(),
            "glass_supported": crate::palette::platform_glass_supported(),
            "theme": app.theme_pref.as_str(),
        },
        "translation": {
            "clip_id": app.translation.reader.clip_id,
            "title_display_plan": {
                "primary": crate::ui::reader_pane::article_head::article_title_display_plan(
                    app.translation.reader.mode,
                    &app.clip_reader.as_ref().and_then(|c| c.item.as_ref()).map(|i| i.title.clone()).unwrap_or_default(),
                    app.translation.reader.title_translation(),
                ).0,
                "secondary": crate::ui::reader_pane::article_head::article_title_display_plan(
                    app.translation.reader.mode,
                    &app.clip_reader.as_ref().and_then(|c| c.item.as_ref()).map(|i| i.title.clone()).unwrap_or_default(),
                    app.translation.reader.title_translation(),
                ).1,
            },
            "mode": app.translation.reader.mode.as_str(),
            "status": format!("{:?}", app.translation.reader.status),
            "blocks": app.translation.reader.blocks.len(),
            "units": app.translation.reader.translatable_unit_count(),
            "html_table_degraded": app.translation.reader.blocks.iter()
                .filter(|b| b.degraded.as_deref() == Some("html_table")).count(),
            "failed": app.translation.reader.failed.len(),
            "title_failed": app.translation.reader.title_failed.is_some(),
            "batch_events": app.translation.reader.batch_events,
            "rebuild_requests_coalesced": app.translation.reader.batch_events.saturating_sub(app.translation.reader.rebuild_count),
            "rebuild_count": app.translation.reader.rebuild_count,
            "display_parse_count": app.translation.reader.display_parse_count,
            "full_remeasure_count": app.translation.reader.full_remeasure_count,
            "nested_text_view_count": 0,
            "rebuild_scheduled": app.translation.reader.rebuild_scheduled,
            "reader_scroll_top": app.clip_reader.as_ref().and_then(|c| c.last_scroll_top),
            "reader_scroll_px": app.clip_reader.as_ref().map(|c| c.last_scroll_px),
            "display_markdown": app.clip_reader.as_ref().and_then(|c| c.display_markdown.clone()),
            "toc": app.clip_reader.as_ref().map(|c| {
                c.toc.iter().map(|entry| json!({
                    "level": entry.level,
                    "title": entry.title,
                    "block_ix": entry.block_ix,
                })).collect::<Vec<_>>()
            }),
            "title_translation": app.translation.reader.title_translation(),
            "failed_ids": app.translation.reader.failed.keys().cloned().collect::<Vec<_>>(),
            "translations": app.translation.reader.translations,
        },
        "focus": {
            "search": app.navigation.search_focused,
            "search_text": app.navigation.search_text,
            "search_open": app.navigation.search_open,
            "panel_query": app.navigation.search_panel.as_ref().map(|p| p.query.clone()),
            "dialog": dialog,
            "storage_confirm_selected": app.storage.confirm.as_ref().map(|c| c.confirm_focused),
            "undo_depth": app.undo_stack.len(),
            "submitted_jobs": crate::bg::DEVTOOLS_JOB_SUBMISSIONS.load(std::sync::atomic::Ordering::Relaxed),
            "inline_folder": inline_folder,
            "reader_find": reader_find,
            "editing_annotation": editing_annotation,
            "note_editor": note_editor,
            "annotation_panel_open": app
                .clip_reader
                .as_ref()
                .is_some_and(|c| c.annotations_open),
            "media_panel_target": app
                .media_notes
                .panel_target
                .as_ref()
                .map(|t| format!("{t:?}")),
        },
    })
}
