//! Development state snapshot serialization.
use super::*;

/// Quiet 图库状态：阶段、分组映射与总量，供 E2E 断言入口、分组与计数。
fn quiet_gallery_json(app: &crate::AppView) -> serde_json::Value {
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

/// 第一张 Quiet 图片（平铺顺序）；E2E 命令用。
pub(super) fn first_quiet_image(app: &crate::AppView) -> Option<fullfold_core::quiet_gallery::QuietImage> {
    app.quiet.flat.first().cloned()
}

fn nav_name(nav: &crate::NavSel) -> &'static str {
    match nav {
        crate::NavSel::All => "all",
        crate::NavSel::Unread => "unread",
        crate::NavSel::Inbox => "inbox",
        crate::NavSel::Archived => "archived",
        crate::NavSel::Highlighted => "highlighted",
        crate::NavSel::Uncategorized => "uncategorized",
        crate::NavSel::Untagged => "untagged",
        crate::NavSel::Tag(_) => "tag",
        crate::NavSel::Folder(_) => "folder",
        crate::NavSel::Trash => "trash",
        crate::NavSel::QuietRepo(_) => "quiet-repo",
    }
}

fn snapshot_state_name(state: &crate::snapshot_webview::SnapshotState) -> String {
    use crate::snapshot_webview::SnapshotState;
    match state {
        SnapshotState::Idle => "Idle".to_string(),
        SnapshotState::Creating => "Creating".to_string(),
        SnapshotState::Ready => "Ready".to_string(),
        SnapshotState::Failed(reason) => format!("Failed: {reason}"),
    }
}

pub(super) fn write_state_at(path: &Path, app: &AppView, phase: &str, opened_fallback: &str, matrix_probe: serde_json::Value) {
    let overlay = app.modal.overlay.as_ref();
    let clip = app.clip_reader.as_ref();
    let displayed = clip.and_then(|c| c.item.as_ref()).map(|i| i.id.clone());
    // 快照页内一次性配图菜单：仍须对应当前快照文章的真实配图，切文/切模式/越权即视为未打开。
    let snapshot_menu = clip
        .filter(|c| {
            c.view_mode == crate::ui::reader_pane::ReaderViewMode::Snapshot
                && c.snapshot.is_some()
        })
        .and_then(|_| {
            let (item_id, dest) = app.image_adopt_flow.snapshot_menu.as_ref()?;
            app.current_article_image_dest(item_id, dest)
        });
    let opened = clip
        .map(|c| c.id.clone())
        .or_else(|| app.collection.sel_item.as_ref().map(|(id, _, _)| id.clone()))
        .or_else(|| overlay.and_then(|o| o.item_id.clone()))
        .unwrap_or_else(|| opened_fallback.to_string());
    let counts = &app.collection.counts;
    let folders: Vec<serde_json::Value> = app
        .collection.folders
        .iter()
        .map(|folder| {
            serde_json::json!({
                "id": folder.id,
                "name": folder.name,
                "parent": folder.parent,
                "item_count": folder.item_count,
            })
        })
        .collect();
    let rects = &app.devtools_hub.rects;
    // 浏览器插件版本（设置页与启动提示的证据）：实时桥优先，桥未启动时用启动时读到的记录。
    let extension_reports: Vec<fullfold_bridge::ExtensionBrowserReport> = match &app.bridge {
        Some(handle) => handle.extension_info().browsers.into_values().collect(),
        None => app.extension_reports.clone(),
    };
    let bundled_extension = crate::extension_version::bundled_version();
    let min_compatible_extension = crate::extension_version::MIN_COMPATIBLE_VERSION;
    let outdated_extensions = crate::extension_version::incompatible_browsers(
        &extension_reports,
        Some(min_compatible_extension),
    );
    let extension_json = serde_json::json!({
        "bundled": bundled_extension,
        "min_compatible": min_compatible_extension,
        "prompted": app.settings.extension_prompted,
        "browsers": extension_reports
            .iter()
            .map(|report| serde_json::json!({
                "browser": report.browser.clone(),
                "version": report.version.clone(),
                "seen_at": report
                    .seen_at
                    .duration_since(web_time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
            }))
            .collect::<Vec<_>>(),
        "outdated": outdated_extensions
            .iter()
            .map(|browser| serde_json::json!({
                "browser": browser.browser.clone(),
                "version": browser.version.clone(),
            }))
            .collect::<Vec<_>>(),
    });
    let extension_json = super::eagle_dev::with_pair_code(app, extension_json);
    let body = super::search_extra::inject(serde_json::json!({
        "phase": phase,
        "pid": std::process::id(),
        "version": crate::version::display(),
        "space": app.space.as_str(),
        "theme": app.theme_pref.as_str(),
        "settings_tab": app.window_controls.settings_tab.map(settings_tab_name),
        "settings_language_open": app.window_controls.settings_language_open,
        "language": app.settings.language,
        "dev_samples": app.dev_samples_state,
        "reader_line_height": app.settings.reader_line_height,
        "reader_width": app.settings.reader_width,
        "total": app.collection.total,
        "item_count": app.collection.items.len(),
        "tag_counts": app
            .collection
            .tags
            .iter()
            .map(|tc| serde_json::json!({ "name": tc.name, "count": tc.count }))
            .collect::<Vec<_>>(),
        "selection_ids": app.collection.selection.clone(),
        "item_ids": app
            .collection
            .items
            .iter()
            .take(200)
            .map(|item| item.id.clone())
            .collect::<Vec<_>>(),
        "item_origins": app
            .collection
            .items
            .iter()
            .filter_map(|item| {
                item.origin.as_ref().map(|origin| {
                    serde_json::json!({
                        "id": item.id,
                        "source": origin.source.as_str(),
                        "repo": origin.repo_name,
                        "repo_id": origin.repo_id,
                        "folder": origin.folder,
                        "rel": origin.rel,
                        "tags": item.tags,
                    })
                })
            })
            .collect::<Vec<_>>(),
        "external_search": {
            "active": app.external_search.active,
            "pending": app.external_search.pending,
            "total": app.external_search.total,
            "loaded": app.external_search.items.len(),
            "truncated": app.external_search.truncated,
            "generation": app.external_search.generation,
            "round": app.external_search.round,
            "synced_repos": app.external_search.synced_repos.iter().cloned().collect::<Vec<_>>(),
        },
        "nav": nav_name(&app.navigation.nav),
        "nav_folder": match &app.navigation.nav {
            crate::NavSel::Folder(id) => Some(id.clone()),
            _ => None,
        },
        "opened": opened,
        "settings_open": app.window_controls.settings_tab.is_some(),
        "shortcut_recording": app.window_controls.shortcut_recording.clone(),
        "shortcut_recording_error": app.window_controls.shortcut_recording_error,
        "shortcut_conflict": app.window_controls.shortcut_conflict.as_ref().map(|c| serde_json::json!({
            "command": c.command_id,
            "chord": c.chord.to_wire(),
            "conflict": c.conflict_id,
        })),
        "shortcut_overrides": app.settings.shortcut_overrides,
        "notices": app
            .notices
            .cards
            .iter()
            .map(|card| card.key.clone())
            .collect::<Vec<_>>(),
        "extension": extension_json,
        "clip_reader": clip.map(|c| c.id.clone()),
        "reader_item": displayed,
        "reader_article": clip
            .and_then(|c| c.item.as_ref())
            .map(|i| i.kind == crate::api::ItemKind::Article),
        "reader_ready": clip.and_then(|c| c.item.as_ref()).is_some(),
        "reader_pending_find": clip.and_then(|c| c.pending_find.clone()),
        "reader_find": clip.map(|c| serde_json::json!({
            "open": c.find.open,
            "focus": c.find.focused,
            "query": c.find.run.query,
            "count": c.find.run.total(),
            "active": c.find.run.active,
        })),
        "reader_scroll_top": clip.and_then(|c| c.last_scroll_top),
        "reader_has_snapshot": clip.map(|c| c.snapshot.is_some()).unwrap_or(false),
        "reader_view": clip.map(|c| match c.view_mode {
            crate::ui::reader_pane::ReaderViewMode::Clean => "clean",
            crate::ui::reader_pane::ReaderViewMode::Snapshot => "snapshot",
        }),
        "snapshot_state": snapshot_state_name(&app.snapshot_webview.state()),
        "inline_video": {
            "active": app.video.active_video.as_ref().map(|(i, v)| serde_json::json!([i, v])),
            "error": app.video.inline_play_error.as_ref().map(|((i, v), m)| serde_json::json!({"item": i, "vid": v, "msg": m})),
            "resume_sec": app.video.resume_sec.iter().map(|((i, v), s)| (format!("{i}:{v}"), serde_json::json!(s))).collect::<serde_json::Map<String, serde_json::Value>>(),
            "video_probe": {
                "origin": [app.video.video_rect_probe.get().origin.0, app.video.video_rect_probe.get().origin.1],
                "size": [app.video.video_rect_probe.get().size.0, app.video.video_rect_probe.get().size.1],
                "paint_gen": app.video.video_rect_probe.get().paint_gen,
            },
            "scroll_probe": {
                "origin": [app.video.scroll_rect_probe.get().origin.0, app.video.scroll_rect_probe.get().origin.1],
                "size": [app.video.scroll_rect_probe.get().size.0, app.video.scroll_rect_probe.get().size.1],
                "paint_gen": app.video.scroll_rect_probe.get().paint_gen,
            },
            "paint_gen": app.video.paint_gen,
        },
        "preview_video": {
            "overlay_open": app.modal.overlay.is_some(),
            "key": app.current_preview_video_key(),
            "standalone": app.video.standalone.as_ref().map(|v| serde_json::json!({
                "key": v.key,
                "mount_id": v.mount_id,
                "title": v.title,
                "file": v.file.display().to_string(),
                "width": v.width,
                "height": v.height,
                "autoplay": v.autoplay,
                "resume_sec": v.resume_sec,
            })),
            "resume_sec": app.video.standalone_resume.iter().map(|(k, s)| (k.clone(), serde_json::json!(s))).collect::<serde_json::Map<String, serde_json::Value>>(),
            "video_probe": {
                "origin": [app.video.video_rect_probe.get().origin.0, app.video.video_rect_probe.get().origin.1],
                "size": [app.video.video_rect_probe.get().size.0, app.video.video_rect_probe.get().size.1],
                "paint_gen": app.video.video_rect_probe.get().paint_gen,
            },
        },
        "scale_factor": app.dev_scale,
        "viewport": { "w": app.viewport_w, "h": app.viewport_h },
        "selection": app.collection.selection.len(),
        "image_preview": app.modal.image_preview.as_ref().map(|p| {
            let vp = app.viewer_viewport(crate::ui::image_viewer::ViewerSurface::ImagePreview);
            let scale = vp
                .map(|v| app.viewer_scale(crate::ui::image_viewer::ViewerSurface::ImagePreview, &v))
                .unwrap_or(1.0);
            serde_json::json!({
                "open": true,
                "path": p.path.display().to_string(),
                "anchor": match &p.anchor {
                    crate::ImagePreviewAnchor::Reader { .. } => "reader",
                    crate::ImagePreviewAnchor::ReaderOverlay { .. } => "reader_overlay",
                },
                "zoom": vp.map(|v| if v.fit_scale() > 0.0 { scale / v.fit_scale() } else { 1.0 }).unwrap_or(1.0),
                "scale": scale,
                "fit": vp.map(|v| v.fit_scale()),
                "max": vp.map(|v| v.max_scale()),
                "actual": vp.is_some_and(|v| p.viewer.is_actual(&v)),
                "pan": [p.viewer.pan.0, p.viewer.pan.1],
                "dragging": p.viewer.drag.is_some(),
            })
        }),
        "quiet_gallery": quiet_gallery_json(app), "cloud_sync": super::cloud_scene::state_json(app),
        "quiet_motion": {
            "hover": app.presentation.quiet_motion_hold.hover.as_ref().map(|(_, p)| *p).unwrap_or_else(|| {
                app.presentation.quiet_hover_tweens
                    .values()
                    .map(|tw| tw.value(std::time::Instant::now()))
                    .fold(0.0f32, f32::max)
            }),
            "hover_rows": app
                .presentation.quiet_hover_tweens
                .iter()
                .map(|(k, tw)| (k.clone(), serde_json::json!(tw.value(std::time::Instant::now()))))
                .collect::<serde_json::Map<String, serde_json::Value>>(),
            "enter": app.presentation.quiet_enter.as_ref().map(|(id, tw)| serde_json::json!({
                "repo": id,
                "value": tw.value(std::time::Instant::now()),
            })),
            "hold_hover": app.presentation.quiet_motion_hold.hover.as_ref().map(|(name, p)| serde_json::json!({
                "repo": name,
                "value": p,
            })),
            "hold_enter": app.presentation.quiet_motion_hold.enter.as_ref().map(|(name, p)| serde_json::json!({
                "repo": name,
                "value": p,
            })),
        },
        "quiet_repo_picker": app.quiet.repo_picker.as_ref().map(|picker| serde_json::json!({
            "loading": picker.loading,
            "has_cli": picker.bin.is_some(),
            "error": picker.error,
            "libraries": picker.libraries.iter().map(|lib| serde_json::json!({
                "name": lib.name,
                "path": lib.path,
                "available": lib.available,
                "default": lib.is_default,
            })).collect::<Vec<_>>(),
        })),
        "marquee_active": app.collection.marquee.as_ref().map(|m| m.active).unwrap_or(false),
        "toc_len": clip.map(|c| c.toc.len()).unwrap_or(0),
        "reader_annotation": clip.map(|c| serde_json::json!({
            "active": c.active_hl_id,
            "pill_open": c.active_hl_pill_open,
            "hovered": c.hovered_hl_id,
            "peek": c.peek_hl_id,
            "editing": c.editing_hl.as_ref().map(|(id, _, _)| id.clone()),
            "margin_visible": c.margin_visible,
            "count": c.item.as_ref().map(|i| i.highlights.len()).unwrap_or(0),
        })),
        "anno_open": clip.map(|c| c.annotations_open).unwrap_or(false),
        "anno_mode": clip.and_then(|c| {
            c.annotations_open
                .then(|| if c.margin_visible { "margin" } else { "drawer" })
        }),
        "toc_current": clip.and_then(|c| c.toc_current),
        "toc_open": clip.map(|c| c.toc_open()).unwrap_or(false),
        "toc_pinned": clip.map(|c| c.toc_pinned).unwrap_or(false),
        "toc_hovered": clip.map(|c| c.toc_hovered).unwrap_or(false),
        "toc_dismissed": clip.map(|c| c.toc_dismissed).unwrap_or(false),
        "toc_scroll_start": app.dev_toc_scroll_start,
        "toc_blocks": clip.map(|c| c.toc.iter().map(|e| e.block_ix).collect::<Vec<_>>()),
        "overlay": overlay.map(|o| match o.mode {
            PreviewMode::QuickLook => "quicklook",
            PreviewMode::Detail => "detail",
        }),
        "overlay_zoom": overlay.map(|o| {
            let vp = app.viewer_viewport(crate::ui::image_viewer::ViewerSurface::Overlay);
            let scale = vp
                .map(|v| app.viewer_scale(crate::ui::image_viewer::ViewerSurface::Overlay, &v))
                .unwrap_or(1.0);
            serde_json::json!({
                "zoom": vp.map(|v| if v.fit_scale() > 0.0 { scale / v.fit_scale() } else { 1.0 }).unwrap_or(1.0),
                "scale": scale,
                "fit": vp.map(|v| v.fit_scale()),
                "base": vp.map(|v| v.base_scale()),
                "max": vp.map(|v| v.max_scale()),
                "actual": vp.is_some_and(|v| o.viewer.is_actual(&v)),
                "pan": [o.viewer.pan.0, o.viewer.pan.1],
                "content": vp.map(|v| {
                    let (w, h) = v.content_size(scale);
                    [w, h]
                }),
                "dragging": o.viewer.drag.is_some(),
                "viewport": vp.map(|v| [v.rect.x, v.rect.y, v.rect.w, v.rect.h]),
            })
        }),
        "overlay_item": overlay.and_then(|o| o.item_id.clone()),
        "popup": app.navigation.popup.map(popup_name),
        "filter_picker": {
            "open": app.navigation.filter_picker.open,
            "hex_focused": app.navigation.filter_picker.hex_focused,
            "custom_hex": app.navigation.filter_picker.custom_hex,
        },
        "context_menu": app
            .navigation
            .context_menu
            .as_ref()
            .map(super::context_name::context_menu_name)
            .or_else(|| snapshot_menu.as_ref().map(|_| "reader-image-width")),
        "snapshot_image_menu": snapshot_menu.as_ref().map(|(item_id, dest)| {
            serde_json::json!({ "item": item_id, "dest": dest })
        }),
        "inspector_open": !app.chrome.inspector_state.collapsed(),
        "exif_open": app.interaction.exif_open,
        "view_mode": app.navigation.view_mode.as_str(),
        "search": (!app.navigation.search_text.trim().is_empty()).then(|| app.navigation.search_text.trim()),
        "search_open": app.navigation.search_open,
        "conditions": {
            "tags": app.navigation.conds.tags.clone(),
            "folders": app.navigation.conds.folders.clone(),
            "kinds": app
                .navigation.conds
                .kinds
                .iter()
                .map(|k| match k {
                    crate::api::ItemKind::Image => "image",
                    crate::api::ItemKind::Article => "article",
                    crate::api::ItemKind::Video => "video",
                })
                .collect::<Vec<_>>(),
            "colors": app.navigation.conds.colors.clone(),
            "exts": app.navigation.conds.exts.clone(),
            "sources": app
                .navigation
                .conds
                .sources
                .iter()
                .map(|source| source.as_str())
                .collect::<Vec<_>>(),
            "uncategorized": app.navigation.conds.uncategorized,
            "untagged": app.navigation.conds.untagged,
            "count": app.navigation.conds.count(),
        },
        "sidebar_collapsed": app.chrome.sidebar_collapsed,
        "search_compact": crate::ui::toolbar::search_button_compact(
            app.chrome.sidebar_collapsed,
            app.collection.content_w,
        ),
        "panel_open": app.navigation.search_panel.is_some(),
        "panel_query": app.navigation.search_panel.as_ref().map(|p| p.query.clone()),
        "panel_scope": app.navigation.search_panel.as_ref().map(|p| format!("{:?}", p.scope)),
        "panel_selected": app.navigation.search_panel.as_ref().map(|p| p.selected),
        "panel_hits": app
            .navigation.search_panel
            .as_ref()
            .map(|p| p.title_hits.len() + p.body_hits.len()),
        "panel_title_hits": app.navigation.search_panel.as_ref().map(|p| p.title_hits.len()),
        "panel_title_total": app.navigation.search_panel.as_ref().map(|p| p.title_total),
        "panel_external_hits": app.navigation.search_panel.as_ref().map(|p| p.external_hits.len()),
        "panel_external_total": app.navigation.search_panel.as_ref().map(|p| p.external_total),
        "panel_external_pending": app.navigation.search_panel.as_ref().is_some_and(|p| p.external_pending),
        "panel_source_filter": super::eagle_dev::panel_source_filter(app),
        "panel_origins": app.navigation.search_panel.as_ref().map(|p| {
            p.title_hits
                .iter()
                .filter_map(|item| {
                    item.origin.as_ref().map(|origin| {
                        serde_json::json!({
                            "id": item.id,
                            "source": origin.source.as_str(),
                            "repo": origin.repo_name,
                            "rel": origin.rel,
                        })
                    })
                })
                .collect::<Vec<_>>()
        }),
        "panel_body_hits": app.navigation.search_panel.as_ref().map(|p| p.body_hits.len()),
        "panel_body_total": app.navigation.search_panel.as_ref().map(|p| p.body_total),
        "panel_body_snippets": app
            .navigation.search_panel
            .as_ref()
            .map(|p| p.body_hits.iter().map(|b| b.snippet.clone()).collect::<Vec<_>>()),
        "panel_recents": app.navigation.panel_recents.clone(),
        "welcome_open": app.welcome.is_some(),
        "welcome_can_cancel": app.welcome.as_ref().map(|w| w.can_cancel),
        "quiet_open": app.quiet_integration.quiet_dialog.is_some(),
        "quiet_exporting": app.quiet_integration.quiet_dialog.as_ref().map(|q| q.exporting),
        "quiet_library": app.quiet_integration.quiet_dialog.as_ref().map(|q| q.selected_lib.clone()),
        "quiet_folder": app.quiet_integration.quiet_dialog.as_ref().map(|q| q.selected_folder.clone()),
        "quiet_search": app.quiet_integration.quiet_dialog.as_ref().map(|q| q.search_text.clone()),
        "quiet_highlight": app.quiet_integration.quiet_dialog.as_ref().map(|q| q.include_highlights),
        "quiet_open_after": app.quiet_integration.quiet_dialog.as_ref().map(|q| q.open_after),
        "quiet_lib_menu": app.quiet_integration.quiet_dialog.as_ref().map(|q| q.lib_menu_open),
        "quiet_folder_picker": app
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| q.folder_picker_open),
        "quiet_new_folder_open": app
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| q.new_folder_input.is_some()),
        "quiet_folder_count": app.quiet_integration.quiet_dialog.as_ref().map(|q| q.folders.len()),
        "quiet_libraries": app
            .quiet_integration.quiet_dialog
            .as_ref()
            .map(|q| q.libraries.iter().map(|l| l.name.clone()).collect::<Vec<_>>())
            .unwrap_or_default(),
        "quiet_error": app
            .quiet_integration.quiet_dialog
            .as_ref()
            .and_then(|q| q.error.clone()),
        "export_open": app.quiet_integration.quiet_dialog.is_some(),
        "export_target": app
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| q.target.as_str()),
        "obsidian_vault": app
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| q.obsidian.selected_vault_root.clone()),
        "obsidian_vaults": app
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| {
                q.obsidian
                    .vaults
                    .iter()
                    .map(|v| {
                        serde_json::json!({
                            "name": v.name,
                            "root": v.root.display().to_string(),
                            "attachment": v.attachment_folder,
                            "attachment_rel": v.attachment_rel(),
                            "missing": v.attachment_missing,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default(),
        "obsidian_folder": app
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| q.obsidian.selected_folder.clone()),
        "obsidian_folders": app
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| q.obsidian.folders.clone())
            .unwrap_or_default(),
        "obsidian_folder_picker": app
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| q.obsidian.folder_picker_open),
        "obsidian_new_folder_open": app
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| q.obsidian.new_folder_input.is_some()),
        "obsidian_error": app
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .and_then(|q| q.obsidian.error.clone()),
        "clipboard_prompt": super::clipboard_prompt::prompt_json(app),
        "clipboard_prompt_remembered": super::clipboard_prompt::remembered_json(app),
        "counts": {
            "all": counts.all,
            "inbox": counts.inbox,
            "archived": counts.archived,
            "favorite": counts.favorite,
            "uncategorized": counts.uncategorized,
            "untagged": counts.untagged,
            "unread": counts.unread,
            "highlighted": counts.highlighted,
            "trashed": counts.trashed,
        },
        "folders": folders,
        "rects": {
            "inspector_toggle": rect_json(&rects.inspector_toggle),
            "inspector_panel": rect_json(&rects.inspector_panel),
            "sidebar_inbox_row": rect_json(&rects.sidebar_inbox_row),
            "sidebar_folder_first": rect_json(&rects.sidebar_folder_first),
            "sidebar_tag_first": rect_json(&rects.sidebar_tag_first),
            "chip_clear_all": rect_json(&rects.chip_clear_all),
            "toolbar_search": rect_json(&rects.toolbar_search),
            "toolbar_scan_status": rect_json(&rects.toolbar_scan_status),
            "settings_lang_select": rect_json(&rects.settings_lang_select),
            "settings_glass_row": rect_json(&rects.settings_glass_row),
            "sidebar_title": rect_json(&rects.sidebar_title),
            "sidebar_collapse_btn": rect_json(&rects.sidebar_collapse_btn),
            "reader_header": rect_json(&rects.reader_header),
            "reader_pane": rect_json(&rects.reader_pane),
            "reader_seg": rect_json(&rects.reader_seg),
            "settings_theme_seg": rect_json(&rects.settings_theme_seg),
            "settings_space_seg": rect_json(&rects.settings_space_seg),
            "settings_lh_seg": rect_json(&rects.settings_lh_seg),
            "settings_rw_seg": rect_json(&rects.settings_rw_seg),
            "inspector_preview": rect_json(&rects.inspector_preview),
            "inspector_palette": rect_json(&rects.inspector_palette),

            "toc_panel": rect_json(&rects.toc_panel),
            "toc_rail": rect_json(&rects.toc_rail),
            "toc_first_item": rect_json(&rects.toc_first_item),
            "reader_article_col": rect_json(&rects.reader_article_col),
            "reader_anno_drawer": rect_json(&rects.reader_anno_drawer),
            "reader_anno_panel": rect_json(&rects.reader_anno_panel),
            "reader_tools": {
                "rp:focus": super::rects::tile_rect_json(&app.navigation.tile_rects, "rp:focus", app.viewport_w, app.viewport_h),
                "rp:find": super::rects::tile_rect_json(&app.navigation.tile_rects, "rp:find", app.viewport_w, app.viewport_h),
                "rp:typo": super::rects::tile_rect_json(&app.navigation.tile_rects, "rp:typo", app.viewport_w, app.viewport_h),
                "rp:annotations": super::rects::tile_rect_json(&app.navigation.tile_rects, "rp:annotations", app.viewport_w, app.viewport_h),
                "rp:archive": super::rects::tile_rect_json(&app.navigation.tile_rects, "rp:archive", app.viewport_w, app.viewport_h),
                "rp:more": super::rects::tile_rect_json(&app.navigation.tile_rects, "rp:more", app.viewport_w, app.viewport_h),
                "rp:inspector": super::rects::tile_rect_json(&app.navigation.tile_rects, "rp:inspector", app.viewport_w, app.viewport_h),
            },
            "gallery_tile_first": rect_json(&rects.gallery_tile_first),
            "quiet_card_first": rect_json(&rects.quiet_card_first),
            "quiet_import_inbox_row": rect_json(&rects.quiet_import_inbox_row),
            "quiet_import_folder_first": rect_json(&rects.quiet_import_folder_first),
            "sidebar_folder_add": rect_json(&rects.sidebar_folder_add),
            "quiet_repo_picker": rect_json(&rects.quiet_repo_picker),
            "quiet_repo_picker_first": rect_json(&rects.quiet_repo_picker_first),
            "sidebar_quiet_repo_first": rect_json(&rects.sidebar_quiet_repo_first),
            "quiet_repo_remove_item": rect_json(&rects.quiet_repo_remove_item),
            "dock_view_waterfall": rect_json(&rects.dock_view_waterfall),
            "dock_view_rows": rect_json(&rects.dock_view_rows),
            "dock_view_list": rect_json(&rects.dock_view_list),
            "dock_zoom_out": rect_json(&rects.dock_zoom_out),
            "dock_zoom_in": rect_json(&rects.dock_zoom_in),
            "quiet_prev": rect_json(&rects.quiet_prev),
            "quiet_next": rect_json(&rects.quiet_next),
            "quiet_info": rect_json(&rects.quiet_info),
            "clip_card_first": rect_json(&rects.clip_card_first),
            "drag_ghost": rect_json(&drag_ghost_slot()),

            "quiet_dialog": rect_json(&rects.quiet_dialog),
            "quiet_lib_select": rect_json(&rects.quiet_lib_select),
            "quiet_search": rect_json(&rects.quiet_search),
            "quiet_new_folder": rect_json(&rects.quiet_new_folder),
            "quiet_folder_list": rect_json(&rects.quiet_folder_list),
            "quiet_opt_hl": rect_json(&rects.quiet_opt_hl),
            "quiet_opt_open": rect_json(&rects.quiet_opt_open),
            "quiet_submit": rect_json(&rects.quiet_submit),
            "quiet_cancel": rect_json(&rects.quiet_cancel),
            "quiet_xml": rect_json(&rects.quiet_xml),
            "quiet_close": rect_json(&rects.quiet_close),
            "notice_action": rect_json(&rects.notice_action),
            "notice_close": rect_json(&rects.notice_close), "cloud_page": rect_json(&rects.cloud_page), "conflict_card": rect_json(&rects.conflict_card), "conflict_toggle_diff": rect_json(&rects.conflict_toggle_diff), "conflict_choose_local": rect_json(&rects.conflict_choose_local), "conflict_choose_theirs": rect_json(&rects.conflict_choose_theirs), "conflict_choose_both": rect_json(&rects.conflict_choose_both), "conflict_undo": rect_json(&rects.conflict_undo), "history_modal": rect_json(&rects.history_modal), "history_restore_btn": rect_json(&rects.history_restore_btn), "history_close_btn": rect_json(&rects.history_close_btn),
        },
        "video_tasks": super::state_video::video_tasks_json(app),
        "named_rects": named_rects_json(),        "dev_action_error": app.devtools_hub.action_error,
        "matrix": matrix_probe,
        "compare_windows": app.compare_window_keys(),
        "dev_last_seq": app.devtools_hub.last_seq,
        "dev_cmd_path": app
            .devtools_hub
            .cmd_path
            .as_ref()
            .map(|p| p.display().to_string()),
    }), app, rects);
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
