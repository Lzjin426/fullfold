//! 独立对照窗的打开、去重、内容回填与生命周期清理。

use std::path::{Path, PathBuf};

use crate::{AppView, PreviewSource};

/// 主窗口中心对应的全局屏幕坐标（菜单/顶栏按钮等无拖拽落点时作为对照窗锚点）。
pub(crate) fn window_center_global(window: &gpui_kit::Window) -> (f32, f32) {
    let size = window.viewport_size();
    crate::platform::compare_window::global_point(
        window, (size.width.as_f32() * 0.5, size.height.as_f32() * 0.5),
    )
}

fn path_ext(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

#[cfg(not(target_family = "wasm"))]
mod native {
    use super::*;
    use crate::api::ItemKind;
    use crate::ui::compare_window::{
        CompareOpenDecision, CompareScreen, CompareSource, CompareWindowEntry, CompareWindowSpec,
        CompareWindowView, COMPARE_WINDOW_MIN_H, COMPARE_WINDOW_MIN_W, compare_gallery_key,
        compare_quiet_key, compare_window_size, place_compare_window,
    };
    use crate::PreviewAssetState;
    use crate::ui::compare_window::{
        CompareThumbPlan, compare_thumb_plan, compare_thumb_state,
    };
    use crate::ui::compare_window::apple::classify_quiet_compare_path;
    use gpui_kit::*;
    use std::path::Path;

    impl AppView {
        // ---------- 图库条目 ----------

        fn compare_gallery_asset(&mut self, id: &str, ext: &str) -> PreviewAssetState {
            if crate::media_sniff::ext_is_always_animated(ext) {
                return self.compare_gallery_static_thumb(id);
            }
            if let Some(path) = self.library.orig_cache.get(id).cloned() {
                if crate::media_sniff::is_animated_image_file(&path, ext) {
                    return self.compare_gallery_static_thumb(id);
                }
                let thumb = self.library.thumbs.peek(id, 512);
                return PreviewAssetState::Ready {
                    underlay: crate::preview_underlay(&path, thumb),
                    path,
                };
            }
            if let Some(err) = self.library.orig_failed.get(id).cloned() {
                // 原图失败时优先回退已有静态缩略图；确认没有可显示资源就明确失败，绝不永久 Loading。
                if crate::media_sniff::ext_needs_sniff(ext) {
                    if let Some(path) = self.library.thumbs.peek(id, 512) {
                        return PreviewAssetState::Ready {
                            path,
                            underlay: None,
                        };
                    }
                }
                return PreviewAssetState::Missing(err);
            }
            if self.fake_backend {
                return match self.library.thumbs.peek(id, 512) {
                    Some(path) => PreviewAssetState::Ready {
                        path,
                        underlay: None,
                    },
                    None => PreviewAssetState::Placeholder,
                };
            }
            let thumb = self.thumb_for(id, 512);
            let _ = self.original_for_preview(id);
            match thumb {
                Some(path) => PreviewAssetState::Ready {
                    path,
                    underlay: None,
                },
                None => PreviewAssetState::Loading,
            }
        }

        fn compare_gallery_static_thumb(&mut self, id: &str) -> PreviewAssetState {
            if let Some(path) = self
                .library
                .thumbs
                .get(id, 1024)
                .or_else(|| self.library.thumbs.get(id, 512))
            {
                return PreviewAssetState::Ready {
                    path,
                    underlay: None,
                };
            }
            let failed_1024 = self.library.thumbs.failed(id, 1024);
            let failed_512 = self.library.thumbs.failed(id, 512);
            match compare_thumb_plan(false, false, failed_1024, failed_512) {
                CompareThumbPlan::Request1024 => {
                    let _ = self.thumb_for(id, 1024);
                    compare_thumb_state(false, "缩略图生成失败")
                }
                CompareThumbPlan::Request512 => {
                    // 1024 失败后补发 512 静态回退（thumb_for 自带 pending/failed 去重，不产生请求风暴）。
                    let _ = self.thumb_for(id, 512);
                    compare_thumb_state(false, "缩略图生成失败")
                }
                CompareThumbPlan::Missing => compare_thumb_state(true, "缩略图生成失败"),
                CompareThumbPlan::Ready1024 | CompareThumbPlan::Ready512 => {
                    PreviewAssetState::Ready {
                        path: self
                            .library
                            .thumbs
                            .get(id, 1024)
                            .or_else(|| self.library.thumbs.get(id, 512))
                            .unwrap_or_default(),
                        underlay: None,
                    }
                }
            }
        }

        pub(crate) fn open_compare_window_gallery(
            &mut self,
            id: &str,
            anchor: Option<(f32, f32)>,
            cx: &mut Context<Self>,
        ) {
            let Some(item) = self
                .collection
                .items
                .iter()
                .find(|item| item.id == id)
                .cloned()
            else {
                return;
            };
            if item.kind != ItemKind::Image {
                return;
            }
            let key = compare_gallery_key(id);
            if self.focus_existing_compare(&key, cx) {
                return;
            }
            let asset = self.compare_gallery_asset(id, &item.ext);
            let dims = (item.width > 0 && item.height > 0).then_some((item.width, item.height));
            let source = CompareSource::Gallery {
                id: id.to_string(),
                ext: item.ext.clone(),
            };
            let live_video = self.live_compare_video(&item);
            self.spawn_compare_window(key, item.title, dims, source, asset, live_video, None, anchor, cx);
        }

        // ---------- 外部仓库 / 本机文件 ----------

        fn compare_quiet_asset(
            &mut self,
            abs: &Path,
            image: Option<&fullfold_core::quiet_gallery::QuietImage>,
        ) -> (PreviewAssetState, bool) {
            if !abs.is_file() {
                return (
                    PreviewAssetState::Missing(crate::i18n::tf(
                        "图片文件不存在：{}",
                        &[("0", format!("{}", abs.display()))],
                    )),
                    false,
                );
            }
            let ext = image
                .map(|img| img.ext())
                .unwrap_or_else(|| path_ext(abs));
            if ext == "svg" {
                return (
                    PreviewAssetState::Ready {
                        path: abs.to_path_buf(),
                        underlay: None,
                    },
                    false,
                );
            }
            let needs_thumb = crate::quiet_needs_static_thumb(&ext);
            if !needs_thumb {
                let underlay = self
                    .quiet
                    .thumbs
                    .get(&(abs.to_path_buf(), 512))
                    .and_then(|thumb| crate::preview_underlay(abs, Some(thumb)));
                return (
                    PreviewAssetState::Ready {
                        path: abs.to_path_buf(),
                        underlay,
                    },
                    false,
                );
            }
            (self.compare_quiet_thumb_asset(abs), true)
        }

        pub(crate) fn open_compare_window_quiet(
            &mut self,
            abs: PathBuf,
            name: Option<String>,
            index_hint: Option<usize>,
            anchor: Option<(f32, f32)>,
            cx: &mut Context<Self>,
        ) {
            let apple_class = classify_quiet_compare_path(&abs);
            if !apple_class.is_local() {
                self.open_compare_window_apple(name, apple_class, anchor, cx);
                return;
            }
            let index = index_hint
                .filter(|ix| {
                    self.quiet
                        .item_root(*ix)
                        .zip(self.quiet.flat.get(*ix))
                        .is_some_and(|(root, img)| img.abs_path(&root) == abs)
                })
                .or_else(|| self.quiet.index_by_abs(&abs));
            let image = index.and_then(|ix| self.quiet.flat.get(ix).cloned());
            if image.as_ref().is_some_and(|img| img.is_video) { return; }
            if let Some(ix) = index {
                let is_eagle = self
                    .quiet
                    .item_owner(ix)
                    .map(|owner| owner.kind)
                    .or_else(|| self.active_quiet_repo().map(|repo| repo.kind))
                    == Some(fullfold_core::config::settings::ExternalRepoKind::Eagle);
                if is_eagle {
                    let Some(root) = self.quiet.item_root(ix) else {
                        return;
                    };
                    let Some(rel) = image.as_ref().map(|img| img.rel.clone()) else {
                        return;
                    };
                    if let Err(message) = crate::state::external_search::validate_quiet_original(
                        fullfold_core::config::settings::ExternalRepoKind::Eagle,
                        &root,
                        &rel,
                        abs.clone(),
                    ) {
                        self.show_notice(crate::i18n::tf(
                            "Eagle 原图不可用：{message}",
                            &[("message", message)],
                        ));
                        cx.notify();
                        return;
                    }
                }
            }
            let key = compare_quiet_key(&abs);
            if self.focus_existing_compare(&key, cx) {
                return;
            }
            let title = name
                .or_else(|| image.as_ref().map(|img| img.name.clone()))
                .unwrap_or_else(|| {
                    abs.file_name()
                        .map(|value| value.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
            let dims = match image.as_ref() {
                Some(img) if img.width > 0 && img.height > 0 => Some((img.width, img.height)),
                _ => crate::preview_pixel_size(&abs).map(|(w, h)| (w as u32, h as u32)),
            };
            let (asset, needs_thumb) = self.compare_quiet_asset(&abs, image.as_ref());
            let source = CompareSource::Quiet {
                abs,
                needs_thumb,
            };
            self.spawn_compare_window(key, title, dims, source, asset, None, None, anchor, cx);
        }

        /// 详情预览（按钮 / 拖出窗外）的当前来源。
        pub(crate) fn open_compare_window_for_preview_source(
            &mut self,
            source: PreviewSource,
            index: usize,
            anchor: Option<(f32, f32)>,
            cx: &mut Context<Self>,
        ) {
            match source {
                PreviewSource::Gallery => {
                    let Some(item) = self.collection.items.get(index).cloned() else {
                        return;
                    };
                    if item.kind != ItemKind::Image {
                        return;
                    }
                    self.open_compare_window_gallery(&item.id, anchor, cx);
                }
                PreviewSource::Quiet => {
                    let Some(root) = self.quiet.item_root(index) else {
                        return;
                    };
                    let Some(image) = self.quiet.flat.get(index).cloned() else {
                        return;
                    };
                    let abs = image.abs_path(&root);
                    let name = image.name.clone();
                    self.open_compare_window_quiet(abs, Some(name), Some(index), anchor, cx);
                }
            }
        }

        // ---------- 窗口创建与登记 ----------

        fn display_screens(cx: &App) -> Vec<(CompareScreen, DisplayId)> {
            cx.displays()
                .iter()
                .map(|display| {
                    let bounds = display.visible_bounds();
                    let id = display.id();
                    let (offset, _) = crate::platform::compare_window::screen_coordinates(id);
                    (
                        CompareScreen {
                            id: u64::from(id),
                            x: bounds.origin.x.as_f32() + offset.0,
                            y: bounds.origin.y.as_f32() + offset.1,
                            w: bounds.size.width.as_f32(),
                            h: bounds.size.height.as_f32(),
                        },
                        id,
                    )
                })
                .collect()
        }

        fn live_compare_video(&self, item: &fullfold_core::ItemSummary) -> Option<PathBuf> {
            if !item.is_live_photo {
                return None;
            }
            let rel = item.live_photo_video.as_deref()?;
            self.library_item_dir(item).map(|dir| dir.join(rel))
        }

        #[allow(clippy::too_many_arguments)]
        pub(crate) fn spawn_compare_window(
            &mut self,
            key: String,
            title: String,
            dims: Option<(u32, u32)>,
            source: CompareSource,
            asset: PreviewAssetState,
            live_video: Option<PathBuf>,
            apple: Option<crate::ui::compare_window::apple::CompareAppleView>,
            anchor: Option<(f32, f32)>,
            cx: &mut Context<Self>,
        ) {
            self.compare_windows.prune(cx);
            match self.compare_windows.tracker.begin(&key) {
                CompareOpenDecision::FocusExisting => {
                    self.focus_existing_compare(&key, cx);
                    return;
                }
                CompareOpenDecision::AlreadyOpening => return,
                CompareOpenDecision::OpenNew => {}
            }
            if cx.displays().is_empty() {
                self.compare_windows.tracker.release(&key);
                return;
            }
            let generation = self.compare_windows.tracker.generation();
            let win_size = compare_window_size(dims);
            let display_list = Self::display_screens(cx);
            let screens: Vec<CompareScreen> = display_list.iter().map(|(s, _)| *s).collect();
            let anchor = anchor.unwrap_or_else(|| {
                screens
                    .first()
                    .map(|s| (s.x + s.w * 0.5, s.y + s.h * 0.5))
                    .unwrap_or((320.0, 260.0))
            });
            let (x, y, screen_id) = place_compare_window(anchor, win_size, &screens);
            let (x, y, win_size, screen_id, arrival) = if self.interaction.compare_release.is_none()
                && let Some(target) = self.interaction.compare_drag_preview.landing_target()
            {
                let center = (
                    target.origin.0 + target.size.0 * 0.5,
                    target.origin.1 + target.size.1 * 0.5,
                );
                let target_screen = screens.iter().find(|screen| screen.contains(center))
                    .map(|screen| screen.id).or(screen_id);
                (
                    target.origin.0,
                    target.origin.1,
                    target.size,
                    target_screen,
                    Some(std::mem::take(&mut self.interaction.compare_drag_preview)),
                )
            } else {
                (x, y, win_size, screen_id, None)
            };
            let display_id = screen_id.and_then(|id| {
                display_list
                    .iter()
                    .find(|(screen, _)| screen.id == id)
                    .map(|(_, display)| *display)
            });
            let origin = display_id
                .map(|id| crate::platform::compare_window::screen_coordinates(id).1)
                .unwrap_or_default();
            let window_title = format!("{} · {}", title, crate::i18n::t("独立对照窗"));
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(x - origin.0), px(y - origin.1)),
                    size: size(px(win_size.0), px(win_size.1)),
                })),
                display_id,
                window_min_size: Some(size(
                    px(COMPARE_WINDOW_MIN_W.min(win_size.0)),
                    px(COMPARE_WINDOW_MIN_H.min(win_size.1)),
                )),
                titlebar: Some(TitlebarOptions {
                    title: Some(window_title.into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.), px(13.))),
                }),
                window_background: WindowBackgroundAppearance::Opaque,
                is_resizable: true,
                is_movable: true,
                is_minimizable: true,
                focus: true,
                show: true,
                ..Default::default()
            };
            let (live_muted, live_volume) = crate::state::apple_live::live_photo_audio(
                self.settings.video_muted,
                self.settings.video_volume,
            );
            let spec = CompareWindowSpec { dims, asset, arrival, live_video, live_muted, live_volume, apple };
            let opened = gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| CompareWindowView::new(window, cx, spec))
            });
            cx.spawn(async move |this, cx| match opened.await {
                Ok((handle, view)) => {
                    let weak_view = view.downgrade();
                    let _ = this.update(cx, |app, cx| {
                        app.finish_compare_open(handle, weak_view, key, source, generation, cx);
                    });
                }
                Err(err) => {
                    crate::logging::line("ERROR", &format!("打开独立对照窗失败：{err}"));
                    let _ = this.update(cx, |app, _| {
                        app.compare_windows.tracker.release(&key);
                    });
                }
            })
            .detach();
        }

        fn finish_compare_open(
            &mut self,
            handle: AnyWindowHandle,
            view: WeakEntity<CompareWindowView>,
            key: String,
            source: CompareSource,
            generation: u64,
            cx: &mut Context<Self>,
        ) {
            if self.compare_windows.tracker.finish(&key, generation) {
                if let CompareSource::Apple { local_id } = &source
                    && !crate::ui::compare_window::apple::apple_compare_open_binding_valid(
                        &self.compare_windows.apple,
                        &key,
                        local_id,
                        self.is_apple_repo_active(),
                    )
                {
                    self.compare_windows.tracker.release(&key);
                    self.compare_windows.apple.forget(&key);
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                    return;
                }
                let source_for_refresh = source.clone();
                self.compare_windows.entries.push(CompareWindowEntry {
                    key: key.clone(),
                    handle,
                    view: view.clone(),
                    source,
                });
                // 窗口异步创建期间原图/缩略图可能已经到达：登记后立刻按最新缓存回填。
                let asset = match &source_for_refresh {
                    CompareSource::Gallery { id, ext } => {
                        Some(self.compare_gallery_asset(id, ext))
                    }
                    CompareSource::Quiet { abs, needs_thumb } if *needs_thumb => {
                        Some(self.compare_quiet_thumb_asset(abs))
                    }
                    CompareSource::Quiet { .. } | CompareSource::Apple { .. } => None,
                };
                if let (Some(asset), Some(view)) = (asset, view.upgrade()) {
                    view.update(cx, |view, cx| {
                        view.set_asset(asset);
                        cx.notify();
                    });
                }
                if matches!(&source_for_refresh, CompareSource::Apple { .. }) {
                    self.sync_compare_apple_window(&key, &view, cx);
                }
                let _ = handle.update(cx, |_, window, cx| {
                    if let Some(view) = view.upgrade() {
                        view.update(cx, |view, cx| view.apply_pin(true, window, cx));
                    }
                    crate::platform::compare_window::show_pinned_first_frame(window);
                });
                cx.notify();
            } else {
                // 切库/关主窗发生在异步打开途中：立刻关掉这张迟到的旧库对照窗。
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        }

        fn compare_quiet_thumb_asset(&mut self, abs: &Path) -> PreviewAssetState {
            let key1024 = (abs.to_path_buf(), 1024);
            let key512 = (abs.to_path_buf(), 512);
            if let Some(path) = self.quiet.thumbs.get(&key1024) {
                return PreviewAssetState::Ready {
                    path,
                    underlay: None,
                };
            }
            if let Some(path) = self.quiet.thumbs.get(&key512) {
                return PreviewAssetState::Ready {
                    path,
                    underlay: None,
                };
            }
            let failed_1024 = self.quiet.thumbs.failed(&key1024);
            let failed_512 = self.quiet.thumbs.failed(&key512);
            match compare_thumb_plan(false, false, failed_1024, failed_512) {
                CompareThumbPlan::Request1024 => {
                    self.quiet.thumbs.request_pinned(&key1024, &self.bg);
                    compare_thumb_state(false, "这张 Quiet 图片暂时无法解码")
                }
                CompareThumbPlan::Request512 => {
                    // 1024 失败后按预算补发 512 静态回退；request_pinned 对在途/失败键去重。
                    self.quiet.thumbs.request_pinned(&key512, &self.bg);
                    compare_thumb_state(false, "这张 Quiet 图片暂时无法解码")
                }
                CompareThumbPlan::Missing => {
                    compare_thumb_state(true, "这张 Quiet 图片暂时无法解码")
                }
                CompareThumbPlan::Ready1024 | CompareThumbPlan::Ready512 => {
                    PreviewAssetState::Loading
                }
            }
        }

        pub(crate) fn focus_existing_compare(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
            self.compare_windows.prune(cx);
            match self.compare_windows.tracker.decision(key) {
                CompareOpenDecision::OpenNew => false,
                CompareOpenDecision::AlreadyOpening => true,
                CompareOpenDecision::FocusExisting => {
                    if let Some(entry) = self
                        .compare_windows
                        .entries
                        .iter()
                        .find(|entry| entry.key == key)
                    {
                        let _ = entry
                            .handle
                            .update(cx, |_, window, _| window.activate_window());
                    } else {
                        self.compare_windows.tracker.release(key);
                        return false;
                    }
                    true
                }
            }
        }

        // ---------- 内容异步回填 ----------

        pub(crate) fn sync_compare_gallery_original(
            &mut self,
            id: &str,
            result: &std::result::Result<PathBuf, String>,
            cx: &mut Context<Self>,
        ) {
            let targets: Vec<(WeakEntity<CompareWindowView>, String)> = self
                .compare_windows
                .entries
                .iter()
                .filter_map(|entry| match &entry.source {
                    CompareSource::Gallery { id: entry_id, ext } if entry_id == id => {
                        Some((entry.view.clone(), ext.clone()))
                    }
                    _ => None,
                })
                .collect();
            if targets.is_empty() {
                return;
            }
            let thumb = self.library.thumbs.peek(id, 1024).or_else(|| self.library.thumbs.peek(id, 512));
            let thumb_failed = self.library.thumbs.failed(id, 1024) && self.library.thumbs.failed(id, 512);
            for (weak, ext) in targets {
                let asset = crate::ui::compare_window::asset::compare_asset_from_result(result, &ext, thumb.clone(), thumb_failed);
                let asset = match (&asset, result) {
                    (PreviewAssetState::Loading, Err(_)) if crate::media_sniff::ext_needs_sniff(&ext) => {
                        self.compare_gallery_asset(id, &ext)
                    }
                    _ => asset,
                };
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |view, cx| {
                        view.set_asset(asset);
                        cx.notify();
                    });
                }
            }
        }

        pub(crate) fn sync_compare_gallery_thumb(&mut self, id: &str, cx: &mut Context<Self>) {
            let exts: Vec<String> = self
                .compare_windows
                .entries
                .iter()
                .filter_map(|entry| match &entry.source {
                    CompareSource::Gallery { id: entry_id, ext } if entry_id == id => {
                        Some(ext.clone())
                    }
                    _ => None,
                })
                .collect();
            for ext in exts {
                let asset = self.compare_gallery_asset(id, &ext);
                let target: Vec<WeakEntity<CompareWindowView>> = self
                    .compare_windows
                    .entries
                    .iter()
                    .filter(|entry| {
                        matches!(&entry.source, CompareSource::Gallery { id: entry_id, ext: entry_ext }
                            if entry_id == id && entry_ext == &ext)
                    })
                    .map(|entry| entry.view.clone())
                    .collect();
                for weak in target {
                    if let Some(view) = weak.upgrade() {
                        let next = asset.clone();
                        view.update(cx, |view, cx| {
                            view.set_asset(next);
                            cx.notify();
                        });
                    }
                }
            }
        }

        pub(crate) fn sync_compare_quiet_thumb(
            &mut self,
            source: &Path,
            cx: &mut Context<Self>,
        ) {
            if crate::platform::apple_photos::source_local_id(source).is_some() {
                self.sync_compare_apple_thumb(source, cx);
                return;
            }
            let targets: Vec<WeakEntity<CompareWindowView>> = self
                .compare_windows
                .entries
                .iter()
                .filter_map(|entry| match &entry.source {
                    CompareSource::Quiet { abs, needs_thumb } if *needs_thumb && abs == source => {
                        Some(entry.view.clone())
                    }
                    _ => None,
                })
                .collect();
            if targets.is_empty() {
                return;
            }
            let asset = self.compare_quiet_thumb_asset(source);
            for weak in targets {
                if let Some(view) = weak.upgrade() {
                    let asset = asset.clone();
                    view.update(cx, |view, cx| {
                        view.set_asset(asset);
                        cx.notify();
                    });
                }
            }
        }

        // ---------- 生命周期与调试入口 ----------

        pub(crate) fn close_all_compare_windows(&mut self, cx: &mut Context<Self>) {
            self.compare_windows.tracker.clear_for_library_switch();
            self.compare_windows.apple.clear();
            let entries: Vec<CompareWindowEntry> = self.compare_windows.entries.drain(..).collect();
            for entry in entries {
                let _ = entry
                    .handle
                    .update(cx, |_, window, _| window.remove_window());
            }
        }

        pub(crate) fn compare_window_keys(&self) -> Vec<String> {
            self.compare_windows.tracker.keys().to_vec()
        }

        pub(crate) fn set_first_compare_pin(&mut self, pinned: bool, cx: &mut Context<Self>) {
            self.compare_windows.prune(cx);
            let Some(entry) = self.compare_windows.entries.first() else {
                return;
            };
            let handle = entry.handle;
            let weak = entry.view.clone();
            let _ = handle.update(cx, |_, window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |view, cx| view.apply_pin(pinned, window, cx));
                }
            });
        }

        pub(crate) fn toggle_first_compare_pin(&mut self, cx: &mut Context<Self>) {
            self.compare_windows.prune(cx);
            let Some(entry) = self.compare_windows.entries.first() else {
                return;
            };
            let handle = entry.handle;
            let weak = entry.view.clone();
            let _ = handle.update(cx, |_, window, cx| {
                if let Some(view) = weak.upgrade() {
                    view.update(cx, |view, cx| view.toggle_pin(window, cx));
                }
            });
        }
    }
}

#[cfg(target_family = "wasm")]
impl AppView {
    pub(crate) fn open_compare_window_gallery(
        &mut self,
        _id: &str,
        _anchor: Option<(f32, f32)>,
        _cx: &mut gpui_kit::Context<Self>,
    ) {
    }

    pub(crate) fn open_compare_window_quiet(
        &mut self,
        _abs: PathBuf,
        _name: Option<String>,
        _index_hint: Option<usize>,
        _anchor: Option<(f32, f32)>,
        _cx: &mut gpui_kit::Context<Self>,
    ) {
    }

    pub(crate) fn open_compare_window_for_preview_source(
        &mut self,
        _source: PreviewSource,
        _index: usize,
        _anchor: Option<(f32, f32)>,
        _cx: &mut gpui_kit::Context<Self>,
    ) {
    }

    pub(crate) fn close_all_compare_windows(&mut self, _cx: &mut gpui_kit::Context<Self>) {}

    pub(crate) fn sync_compare_gallery_original(
        &mut self,
        _id: &str,
        _result: &std::result::Result<PathBuf, String>,
        _cx: &mut gpui_kit::Context<Self>,
    ) {
    }

    pub(crate) fn sync_compare_gallery_thumb(&mut self, _id: &str, _cx: &mut gpui_kit::Context<Self>) {}

    pub(crate) fn sync_compare_quiet_thumb(
        &mut self,
        _source: &Path,
        _cx: &mut gpui_kit::Context<Self>,
    ) {
    }

    pub(crate) fn compare_window_keys(&self) -> Vec<String> {
        Vec::new()
    }

    pub(crate) fn set_first_compare_pin(&mut self, _pinned: bool, _cx: &mut gpui_kit::Context<Self>) {}

    pub(crate) fn toggle_first_compare_pin(&mut self, _cx: &mut gpui_kit::Context<Self>) {}
}
