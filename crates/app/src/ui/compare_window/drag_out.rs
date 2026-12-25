//! 把图片直接拖出主窗口外松手：自动识别为「打开独立对照窗」。
//!
//! - 窗内拖拽仍走 GPUI 原有 `DragItems` / `DragQuietImages` 侧栏归类拖放，互不冲突；
//! - 只有鼠标越出主窗口视口并在窗外松手、且拖拽对象是单张图片时才打开对照窗；
//! - 松手位置附近定位新窗口，绝不往桌面写任何副本文件。

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::*;

use crate::api::{ItemId, ItemKind};
use crate::palette::RADIUS_PILL;
use crate::ui::image_viewer::ViewerSurface;
use crate::ui::widgets::{icon_el, pill_shadow};
use crate::{AppView, Job, PreviewMode, PreviewSource, QuietDragItem};
use std::path::{Path, PathBuf};

use super::logic::{
    DragOutPayload, DragOutState, PreviewDragOutState, drag_release_opens_compare,
    pointer_outside_viewport,
};

pub(crate) struct DragOriginal {
    id: ItemId,
    response: async_channel::Receiver<Option<PathBuf>>,
    path: Option<PathBuf>,
}

pub(crate) enum CompareRelease {
    Gallery(ItemId),
    External {
        path: PathBuf,
        name: String,
        index: Option<usize>,
    },
}

impl AppView {
    /// 主图库网格/行/剪藏列表卡片拖拽：记录载荷与是否越出视口（由 root 的 on_drag_move 驱动）。
    ///
    /// 资格判定与拖出松手共用 `reader_popout::drag_out_target`：
    /// 单张图片 → 对照窗；单篇剪藏 → 独立阅读窗；窗内/多选/命中内部投递 → 只走归类。
    pub(crate) fn note_compare_drag_library(
        &mut self,
        ids: Vec<ItemId>,
        local: (f32, f32),
        viewport: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let kind = ids.first().and_then(|id| self.library_item_kind(id));
        let outside = pointer_outside_viewport(local, viewport);
        // 资格只看 kind + 数量（与越界无关）：快速越界松手没有最后一帧 drag_move 也能开窗。
        let eligibility = crate::ui::reader_popout::drag_eligibility(kind, ids.len());
        if self.interaction.copy_image_drag && eligibility.compare_image && outside {
            let thumb = self.library.thumbs.peek(&ids[0], 512);
            let original = self.drag_original(&ids[0]);
            if self.start_copy_image_drag(original.as_deref(), thumb.as_deref(), window, cx) {
                return;
            }
        } else if eligibility.compare_image && !self.interaction.copy_image_drag {
            self.interaction.compare_drag_preview.follow(
                window,
                local,
                outside,
                false,
                (cx.reduce_motion() || !crate::motion::ui_motion_enabled()),
            );
        }
        self.interaction.drag_out = Some(DragOutState {
            payload: DragOutPayload::Library(ids),
            eligible: eligibility.eligible,
            clip_popout: eligibility.clip_popout,
            outside,
            local,
        });
    }

    /// 拖拽条目类型查找：优先网格/列表集合，再退到单选详情与当前阅读条目。
    fn library_item_kind(&self, id: &str) -> Option<ItemKind> {
        if let Some(item) = self.collection.items.iter().find(|item| item.id == id) {
            return Some(item.kind);
        }
        if let Some((cur, item, _)) = &self.collection.sel_item
            && cur == id
        {
            return Some(item.kind);
        }
        if let Some(item) = self.collection.sel_items.iter().find(|item| item.id == id) {
            return Some(item.kind);
        }
        self.clip_reader
            .as_ref()
            .and_then(|clip| clip.item.as_ref())
            .filter(|item| item.id == id)
            .map(|item| item.kind)
    }

    /// 外部仓库图库卡片/列表行拖拽：同上，独立载荷类型不与侧栏归类混用。
    pub(crate) fn note_compare_drag_quiet(
        &mut self,
        items: Vec<QuietDragItem>,
        local: (f32, f32),
        viewport: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let eligible = items.len() == 1 && !items[0].is_video;
        let outside = pointer_outside_viewport(local, viewport);
        if self.interaction.copy_image_drag && eligible && outside {
            let thumb = self.external_drag_thumbnail(&items[0].abs);
            if self.start_copy_image_drag(Some(&items[0].abs), thumb.as_deref(), window, cx) {
                return;
            }
        } else if eligible && !self.interaction.copy_image_drag {
            self.interaction.compare_drag_preview.follow(
                window,
                local,
                outside,
                false,
                (cx.reduce_motion() || !crate::motion::ui_motion_enabled()),
            );
        }
        self.interaction.drag_out = Some(DragOutState {
            payload: DragOutPayload::Quiet(items),
            eligible,
            clip_popout: false,
            outside,
            local,
        });
    }

    pub(crate) fn external_drag_thumbnail(&mut self, path: &Path) -> Option<PathBuf> {
        self.quiet
            .thumbs
            .get(&(path.to_path_buf(), 512))
            .or_else(|| self.quiet.thumbs.get(&(path.to_path_buf(), 256)))
    }

    pub(crate) fn prepare_drag_original(&mut self, id: &str) {
        if !self.interaction.copy_image_drag || self.fake_backend {
            return;
        }
        let (reply, response) = async_channel::bounded(1);
        self.bg.send(Job::OriginalForDrag(id.to_owned(), reply));
        self.interaction.copy_drag_original = Some(DragOriginal {
            id: id.to_owned(),
            response,
            path: None,
        });
    }

    fn drag_original(&mut self, id: &str) -> Option<PathBuf> {
        let original = self
            .interaction
            .copy_drag_original
            .as_mut()
            .filter(|item| item.id == id)?;
        if let Ok(path) = original.response.try_recv() {
            original.path = path;
        }
        original.path.clone()
    }

    fn start_copy_image_drag(
        &mut self,
        original: Option<&Path>,
        thumb: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !original.is_some_and(|path| {
            crate::platform::compare_window::start_original_drag(window, path, thumb)
        }) {
            return false;
        }
        self.interaction.drag_out = None;
        self.interaction.copy_drag_original = None;
        self.interaction.compare_drag_preview = Default::default();
        self.cancel_viewer_interactions();
        cx.stop_active_drag(window);
        cx.notify();
        true
    }

    pub(crate) fn cancel_compare_drag(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let card = self.interaction.drag_out.take().is_some();
        let preview = self.interaction.preview_drag_out.take().is_some();
        let landing = self.interaction.compare_release.take().is_some();
        self.interaction.compare_drag_preview = Default::default();
        self.interaction.copy_drag_original = None;
        if card {
            cx.stop_active_drag(window);
        }
        if card || preview || landing {
            self.cancel_viewer_interactions();
            cx.notify();
        }
        card || preview || landing
    }

    /// 主窗口松手：用松手帧坐标判定是否开窗（单张图片→对照窗，单篇剪藏→独立阅读窗）；
    /// 窗内松手交回原归类路径，绝不与侧栏归类重复触发。
    pub(crate) fn handle_compare_drag_release(
        &mut self,
        local: (f32, f32),
        viewport: (f32, f32),
        anchor: (f32, f32),
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = self.interaction.drag_out.take() else {
            return false;
        };
        let release_outside = pointer_outside_viewport(local, viewport);
        let eligibility = crate::ui::reader_popout::DragEligibility {
            eligible: state.eligible,
            clip_popout: state.clip_popout,
            compare_image: state.eligible && !state.clip_popout,
        };
        let target = crate::ui::reader_popout::drag_release_action(eligibility, release_outside, false);
        let DragOutState { payload, .. } = state;
        match target {
            Some(crate::ui::reader_popout::DragOutTarget::ReaderPopout) => {
                self.interaction.compare_drag_preview = Default::default();
                if let DragOutPayload::Library(ids) = payload
                    && let Some(id) = ids.into_iter().next()
                {
                    self.open_reader_popout(&id, Some(anchor), cx);
                    return true;
                }
                false
            }
            Some(crate::ui::reader_popout::DragOutTarget::CompareImage)
                if !self.interaction.copy_image_drag =>
            {
                let release = match payload {
                    DragOutPayload::Library(ids) => {
                        ids.into_iter().next().map(CompareRelease::Gallery)
                    }
                    DragOutPayload::Quiet(items) => items.into_iter().next().map(|item| {
                        CompareRelease::External {
                            path: item.abs,
                            name: item.name,
                            index: None,
                        }
                    }),
                };
                if let Some(release) = release {
                    self.release_compare_drag(release, anchor, cx);
                    true
                } else {
                    self.interaction.compare_drag_preview = Default::default();
                    false
                }
            }
            _ => {
                self.interaction.compare_drag_preview = Default::default();
                false
            }
        }
    }

    fn release_compare_drag(
        &mut self,
        release: CompareRelease,
        anchor: (f32, f32),
        cx: &mut Context<Self>,
    ) {
        if self
            .interaction
            .compare_drag_preview
            .begin_landing(anchor, (cx.reduce_motion() || !crate::motion::ui_motion_enabled()))
        {
            self.interaction.compare_release = Some((release, anchor));
            cx.notify();
        } else {
            self.interaction.compare_drag_preview = Default::default();
            self.open_released_compare(release, anchor, cx);
        }
    }

    pub(crate) fn advance_compare_drag(
        &mut self,
        now: web_time::Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.interaction.compare_drag_preview.is_visible()
            && self
                .interaction
                .preview_drag_out
                .as_ref()
                .is_some_and(|drag| !drag.outside)
            && let Some(viewport) = self.viewer_viewport(ViewerSurface::Overlay)
        {
            let rect = viewport.image_rect(
                self.viewer_scale(ViewerSurface::Overlay, &viewport),
                self.viewer_pan(ViewerSurface::Overlay),
            );
            self.interaction
                .compare_drag_preview
                .sync_return_origin(window, (rect.x, rect.y));
        }
        if self.interaction.compare_drag_preview.advance(now) {
            return true;
        }
        if let Some(ticket) = self.interaction.compare_drag_preview.present_return(now) {
            let entity = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = entity.update(cx, |app, _| {
                    app.interaction.compare_drag_preview.finish_return(&ticket);
                });
            });
        }
        if self.interaction.compare_release.is_some() {
            let entity = cx.weak_entity();
            // Opening a platform window is deferred out of the main window's render.
            window.on_next_frame(move |_, cx| {
                let _ = entity.update(cx, |app, cx| {
                    if app.interaction.compare_drag_preview.landing_ready()
                        && let Some((release, anchor)) = app.interaction.compare_release.take()
                    {
                        app.open_released_compare(release, anchor, cx);
                        app.interaction.compare_drag_preview = Default::default();
                    }
                });
            });
        }
        false
    }

    fn open_released_compare(
        &mut self,
        release: CompareRelease,
        anchor: (f32, f32),
        cx: &mut Context<Self>,
    ) {
        let anchor = Some(anchor);
        match release {
            CompareRelease::Gallery(id) => self.open_compare_window_gallery(&id, anchor, cx),
            CompareRelease::External { path, name, index } => {
                self.open_compare_window_quiet(path, Some(name), index, anchor, cx);
            }
        }
    }

    /// 越界拖拽的轻提示：跟随（钳制在主窗内）显示「松手打开独立对照窗」。
    pub(crate) fn render_compare_drag_hint(&self) -> Option<Div> {
        let p = self.palette;
        let local = self
            .interaction
            .drag_out
            .as_ref()
            .filter(|state| state.outside && state.eligible)
            .map(|state| state.local)
            .or_else(|| {
                self.interaction
                    .preview_drag_out
                    .as_ref()
                    .filter(|state| state.outside)
                    .map(|state| state.local)
            })?;
        let copy_supported = crate::platform::compare_window::supports_original_drag();
        let clip_popout = self
            .interaction
            .drag_out
            .as_ref()
            .is_some_and(|state| state.clip_popout);
        let w = if clip_popout {
            176.0
        } else if copy_supported {
            315.0
        } else {
            176.0
        };
        let hint = if clip_popout {
            "松手打开独立阅读窗"
        } else if self.interaction.copy_image_drag {
            "⌥ 拖拽复制原图"
        } else if copy_supported {
            "松手打开独立对照窗 · 按住 ⌥ 起拖复制原图"
        } else {
            "松手打开独立对照窗"
        };
        let h = 30.0;
        let max_x = (self.viewport_w - w - 8.0).max(8.0);
        let max_y = (self.viewport_h - h - 8.0).max(8.0);
        let x = (local.0 - w * 0.5).clamp(8.0, max_x);
        let y = (local.1 - h * 0.5).clamp(8.0, max_y);
        Some(
            h_flex()
                .absolute()
                .left(px(x))
                .top(px(y))
                .h(px(h))
                .px(px(11.))
                .gap(px(6.))
                .rounded(px(RADIUS_PILL))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .shadow(pill_shadow(p.is_dark))
                .items_center()
                .occlude()
                .child(icon_el(IconName::AppWindow, 12., p.accent))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text)
                        .child(crate::i18n::t(hint)),
                ),
        )
    }

    /// 主窗口绘制期注册窗口级 MouseUp 监听：窗外松手也能收到（不依赖元素命中）。
    pub(crate) fn render_compare_drag_watcher(
        &self,
        cx: &Context<Self>,
    ) -> impl IntoElement + 'static {
        let weak = cx.weak_entity();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let down_weak = weak.clone();
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || ev.button != MouseButton::Left {
                        return;
                    }
                    let _ = down_weak.update(cx, |app, cx| {
                        app.cancel_compare_drag(window, cx);
                        app.interaction.copy_image_drag = ev.modifiers.alt
                            && crate::platform::compare_window::supports_original_drag();
                        app.interaction.copy_drag_original = None;
                    });
                });
                let up_weak = weak.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || ev.button != MouseButton::Left {
                        return;
                    }
                    let local = (ev.position.x.as_f32(), ev.position.y.as_f32());
                    let vp = window.viewport_size();
                    let viewport = (vp.width.as_f32(), vp.height.as_f32());
                    let anchor = crate::platform::compare_window::global_point(window, local);
                    let _ = up_weak.update(cx, |app, cx| {
                        if app.handle_compare_drag_release(local, viewport, anchor, cx) {
                            cx.stop_active_drag(window);
                            cx.notify();
                        }
                    });
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    // ---------- 详情预览直接拖出窗外 ----------

    /// 详情预览按下左键：只有按在图片本体上才开始记录潜在拖出。
    pub(crate) fn begin_preview_drag_out(&mut self, surface: ViewerSurface, pointer: (f32, f32)) {
        self.interaction.preview_drag_out = None;
        if surface != ViewerSurface::Overlay {
            return;
        }
        let Some(ov) = &self.modal.overlay else {
            return;
        };
        let (mode, source, index) = (ov.mode, ov.source, ov.index);
        let is_image = match source {
            crate::PreviewSource::Gallery => self
                .collection
                .items
                .get(index)
                .is_some_and(|item| item.kind == ItemKind::Image),
            crate::PreviewSource::Quiet => self
                .quiet
                .flat
                .get(index)
                .is_some_and(|image| !image.is_video),
        };
        if mode != PreviewMode::Detail || !is_image {
            return;
        }
        let Some(vp) = self.viewer_viewport(surface) else {
            return;
        };
        let scale = self.viewer_scale(surface, &vp);
        let pan = self.viewer_pan(surface);
        if vp.contains_image_point(scale, pan, pointer) {
            let rect = vp.image_rect(scale, pan);
            if let PreviewSource::Gallery = source {
                if let Some(id) = self.collection.items.get(index).map(|item| item.id.clone()) {
                    self.prepare_drag_original(&id);
                }
            }
            self.interaction.preview_drag_out = Some(PreviewDragOutState {
                source,
                index,
                size: (rect.w, rect.h),
                grab: (pointer.0 - rect.x, pointer.1 - rect.y),
                outside: false,
                local: pointer,
            });
        }
    }

    /// 详情预览窗口级移动：更新越界标记与提示位置。
    pub(crate) fn update_preview_drag_out(
        &mut self,
        surface: ViewerSurface,
        pointer: (f32, f32),
        pressed_left: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if surface != ViewerSurface::Overlay {
            return false;
        }
        if !pressed_left {
            let cancelled = self.interaction.preview_drag_out.take().is_some();
            if cancelled {
                self.interaction.compare_drag_preview = Default::default();
            }
            return cancelled;
        }
        let viewport = (self.viewport_w, self.viewport_h);
        let Some(state) = &mut self.interaction.preview_drag_out else {
            return false;
        };
        let outside = pointer_outside_viewport(pointer, viewport);
        if !self.interaction.copy_image_drag && state.outside == outside && state.local == pointer {
            return false;
        }
        state.outside = outside;
        state.local = pointer;
        let (source, index, size, grab) = (state.source, state.index, state.size, state.grab);
        if !outside {
            self.interaction.compare_drag_preview.follow(
                window,
                pointer,
                false,
                true,
                (cx.reduce_motion() || !crate::motion::ui_motion_enabled()),
            );
            return true;
        }
        if self.interaction.copy_image_drag {
            let (original, thumb) = match source {
                PreviewSource::Gallery => {
                    let id = self.collection.items.get(index).map(|item| item.id.clone());
                    let thumb = id.as_ref().and_then(|id| self.library.thumbs.peek(id, 512));
                    let original = id.and_then(|id| self.drag_original(&id));
                    (original, thumb)
                }
                PreviewSource::Quiet => {
                    let original = self
                        .quiet
                        .item_root(index)
                        .zip(self.quiet.flat.get(index))
                        .map(|(root, item)| item.abs_path(&root));
                    let thumb = original
                        .as_ref()
                        .and_then(|path| self.external_drag_thumbnail(path));
                    (original, thumb)
                }
            };
            self.start_copy_image_drag(original.as_deref(), thumb.as_deref(), window, cx);
        } else if crate::platform::compare_window::supports_original_drag()
            && !self.interaction.compare_drag_preview.follow(
                window,
                pointer,
                true,
                true,
                (cx.reduce_motion() || !crate::motion::ui_motion_enabled()),
            )
        {
            let mut pending = None;
            let thumb = match source {
                PreviewSource::Gallery => self.collection.items.get(index).and_then(|item| {
                    self.library
                        .thumbs
                        .peek(&item.id, 1024)
                        .or_else(|| self.library.thumbs.peek(&item.id, 512))
                }),
                PreviewSource::Quiet => {
                    pending = self
                        .quiet
                        .item_root(index)
                        .as_ref()
                        .zip(self.quiet.flat.get(index))
                        .map(|(root, item)| item.thumb_source(root));
                    pending.as_ref().and_then(|path| {
                        self.quiet
                            .thumbs
                            .get(&(path.clone(), 1024))
                            .or_else(|| self.external_drag_thumbnail(path))
                    })
                }
            };
            let point = crate::platform::compare_window::global_point(window, pointer);
            let started = self.interaction.compare_drag_preview.start_anchored(
                thumb.as_deref(),
                size,
                0.,
                grab,
                point,
                1.,
                pending.as_deref().map(|path| (path, self.palette.subtle)),
            );
            if started {
                self.interaction.compare_drag_preview.follow(
                    window,
                    pointer,
                    true,
                    true,
                    (cx.reduce_motion() || !crate::motion::ui_motion_enabled()),
                );
            }
            if started && thumb.is_none() {
                if let Some(source) = pending {
                    self.quiet.thumbs.request_pinned(&(source, 512), &self.bg);
                }
            }
        }
        true
    }

    /// 详情预览松手：窗外松手则打开对应图片的独立对照窗。
    pub(crate) fn finish_preview_drag_out(
        &mut self,
        surface: ViewerSurface,
        pointer: (f32, f32),
        viewport: (f32, f32),
        anchor: (f32, f32),
        cx: &mut Context<Self>,
    ) -> bool {
        if surface != ViewerSurface::Overlay {
            return false;
        }
        let Some(state) = self.interaction.preview_drag_out.take() else {
            return false;
        };
        let release_outside = pointer_outside_viewport(pointer, viewport);
        if !self.interaction.copy_image_drag
            && drag_release_opens_compare(release_outside, false, true)
        {
            let release = match state.source {
                PreviewSource::Gallery => self
                    .collection
                    .items
                    .get(state.index)
                    .map(|item| CompareRelease::Gallery(item.id.clone())),
                PreviewSource::Quiet => self
                    .quiet
                    .item_root(state.index)
                    .zip(self.quiet.flat.get(state.index))
                    .map(|(root, item)| CompareRelease::External {
                        path: item.abs_path(&root),
                        name: item.name.clone(),
                        index: Some(state.index),
                    }),
            };
            if let Some(release) = release {
                self.release_compare_drag(release, anchor, cx);
            } else {
                self.interaction.compare_drag_preview = Default::default();
            }
        } else {
            self.interaction.compare_drag_preview = Default::default();
        }
        true
    }
}
