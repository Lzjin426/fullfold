//! Quiet 图库状态快照（devtools 专用，从 state.rs 拆出守住单文件红线）。

use super::*;

/// Quiet 图库状态：阶段、分组映射与总量，供 E2E 断言入口、分组与计数。
pub(super) fn quiet_gallery_json(app: &crate::AppView) -> serde_json::Value {
    use crate::ui::quiet_gallery_view::QuietGalleryPhase;
    let active_repo = match &app.navigation.nav {
        crate::NavSel::QuietRepo(id) => Some(id.clone()),
        _ => None,
    };
    let repos = app
        .quiet.repos
        .iter()
        .map(|repo| {
            serde_json::json!({
                "id": repo.id,
                "name": repo.name,
                "path": repo.path,
                "available": repo.available,
                "kind": repo.kind.as_str(),
                "count": app.quiet.repo_counts.get(&repo.id),
            })
        })
        .collect::<Vec<_>>();
    let mut value = match &app.quiet.phase {
        QuietGalleryPhase::Hidden => serde_json::json!({"phase": "hidden"}),
        QuietGalleryPhase::Loading => serde_json::json!({"phase": "loading"}),
        QuietGalleryPhase::Paused => serde_json::json!({
            "phase": "paused",
            "loaded_repo": app.quiet.loaded_repo,
        }),
        QuietGalleryPhase::Error(message) => serde_json::json!({
            "phase": "error",
            "error": message,
        }),
        QuietGalleryPhase::Ready(gallery) => serde_json::json!({
            "phase": serde_json::json!("ready"),
            "total": gallery.total_images,
            "root": app.quiet.root.as_ref().map(|r| r.display().to_string()),
            "scan_ms": app.quiet.scan_ms,
            "cache_used": app.quiet.cache_used,
            // 平铺视图（当前形态）：去重排序后的前 40 条，供 E2E 断言顺序与去重。
            "flat_total": app.quiet.flat.len(),
            "flat": app.quiet.flat.iter().take(40).map(|i| i.rel.clone()).collect::<Vec<_>>(),
            // 按文档分组（保留的旧模型）：入口不再展示，仅供回归对照。
            "groups": gallery.groups.iter().map(|doc| serde_json::json!({
                "title": doc.title,
                "folder": doc.folder,
                "images": doc.images.len(),
                "rels": doc.images.iter().map(|i| i.rel.clone()).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "uncategorized": gallery.uncategorized.len(),
            "pending": app.quiet.pending,
            // 布局映射（与图库同一套计算）：模式/列数/瓦片宽/行数，供 E2E 断言滑块与模式生效。
            "layout": {
                "mode": app.quiet.layout_key.0,
                "cols": app.quiet.layout_key.1,
                "tile_w": app.quiet.layout_key.3 as f32 / 2.0,
                "rows": app.quiet.rows.len(),
            },
            "progress": app.quiet.scan_progress.map(|p| serde_json::json!({
                "phase": match p.phase {
                    fullfold_core::quiet_gallery::ScanPhase::Walking => "walking",
                    fullfold_core::quiet_gallery::ScanPhase::ParsingDocs => "parsing",
                    fullfold_core::quiet_gallery::ScanPhase::Assembling => "assembling",
                },
                "images": p.images,
                "docs_done": p.docs_done,
                "docs_total": p.docs_total,
            })),
            "scan_cancel": app.quiet.scan_cancel.is_some(),
        }),
    };
    if let Some(obj) = value.as_object_mut() {
        obj.insert("active_repo".into(), serde_json::json!(active_repo));
        obj.insert("loaded_repo".into(), serde_json::json!(app.quiet.loaded_repo));
        super::eagle_dev::insert_eagle_fields(app, obj);
        // 多仓库常驻内存快照：E2E 可断言切走再切回不会二次扫描。
        obj.insert(
            "memory_repos".into(),
            serde_json::json!(app.quiet.memory.keys().cloned().collect::<Vec<_>>()),
        );
        obj.insert(
            "pending_scroll_y".into(),
            serde_json::json!(app.quiet.pending_scroll_y),
        );
        obj.insert("repos".into(), serde_json::json!(repos));
        obj.insert(
            "picker_open".into(),
            serde_json::json!(app.quiet.repo_picker.is_some()),
        );
        obj.insert(
            "obsidian_picker_open".into(),
            serde_json::json!(app.quiet.obsidian_picker.is_some()),
        );
        let permission = match app.quiet.apple.permission {
            fullfold_core::apple_photos::PhotoPermission::NotDetermined => "not_determined",
            fullfold_core::apple_photos::PhotoPermission::Restricted => "restricted",
            fullfold_core::apple_photos::PhotoPermission::Denied => "denied",
            fullfold_core::apple_photos::PhotoPermission::Authorized => "authorized",
            fullfold_core::apple_photos::PhotoPermission::Limited => "limited",
        };
        obj.insert(
            "apple".into(),
            serde_json::json!({
                "permission": permission,
                "checked": app.quiet.apple.permission_checked,
                "auth_pending": app.quiet.apple.auth_pending,
                "view": app.quiet.apple.view.as_str(),
                "active": app.quiet.apple.active,
                "counts": app.quiet.apple_view_counts_cached(),
                "thumb_entries": app.quiet.thumbs.apple_thumb_entries(), "auto_inflight": app.quiet.apple.auto.in_flight.len(), "auto_failed": app.quiet.apple.auto.failed.len(), "auto_retryable": app.quiet.apple.auto.retryable_len(),
                "previews": app.quiet.apple.previews.iter().map(|(k, v)| (k.clone(), match v {
                    crate::state::quiet::ApplePreviewPhase::Idle => serde_json::json!("idle"),
                    crate::state::quiet::ApplePreviewPhase::Loading => serde_json::json!("loading"),
                    crate::state::quiet::ApplePreviewPhase::Ready(_) => serde_json::json!("ready"),
                    crate::state::quiet::ApplePreviewPhase::CloudOnly => serde_json::json!("cloud_only"),
                    crate::state::quiet::ApplePreviewPhase::Failed(_) => serde_json::json!("failed"),
                    crate::state::quiet::ApplePreviewPhase::Canceled => serde_json::json!("canceled"),
                })).collect::<serde_json::Map<String, serde_json::Value>>(),
                "videos": app.quiet.apple.videos.iter().map(|(k, v)| (k.clone(), match v {
                    crate::state::quiet::AppleVideoPhase::Preparing => serde_json::json!("preparing"),
                    crate::state::quiet::AppleVideoPhase::Ready(_) => serde_json::json!("ready"),
                    crate::state::quiet::AppleVideoPhase::CloudOnly => serde_json::json!("cloud_only"),
                    crate::state::quiet::AppleVideoPhase::Failed(_) => serde_json::json!("failed"),
                })).collect::<serde_json::Map<String, serde_json::Value>>(),
            }),
        );
        obj.insert(
            "preview".into(),
            match app
                .modal
                .overlay
                .as_ref()
                .filter(|ov| ov.source == crate::PreviewSource::Quiet)
            {
                Some(ov) => serde_json::json!({
                    "open": true,
                    "index": ov.index,
                    "total": app.quiet.flat.len(),
                    "mode": match ov.mode {
                        crate::PreviewMode::Detail => "detail",
                        crate::PreviewMode::QuickLook => "quicklook",
                    },
                }),
                None => serde_json::json!({"open": false}),
            },
        );
    }
    value
}
