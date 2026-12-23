//! Main-window preview coordination.

use crate::*;

impl AppView {
    /// 清空 QuickLook 背景并把旧纹理入待释放队列。
    pub fn clear_quicklook_backdrop(&mut self) {
        quicklook_blur::retire_backdrop(
            &mut self.quicklook_backdrop,
            &mut self.library.pending_backdrop_releases,
        );
    }

    /// 替换 QuickLook 背景；旧纹理先入队，避免 RenderImage 泄漏。
    pub fn replace_quicklook_backdrop(&mut self, next: Option<quicklook_blur::Backdrop>) {
        quicklook_blur::replace_backdrop(
            &mut self.quicklook_backdrop,
            &mut self.library.pending_backdrop_releases,
            next,
        );
    }

    /// 每帧同步 macOS 快看原生虚化背板；不可用平台是空实现。
    pub(crate) fn sync_quicklook_glass(&self, window: &Window) {
        self.quicklook_glass.sync(self.quicklook_glass_frame(), window);
    }

    /// 原生虚化的显示条件与保护区：仅快看、玻璃开关开启、入场动画可见时。
    pub(crate) fn quicklook_glass_frame(&self) -> Option<quicklook_glass::BlurFrame> {
        if !crate::palette::glass_enabled() || !quicklook_glass::supported() {
            return None;
        }
        let ov = self.modal.overlay.as_ref()?;
        if ov.mode != PreviewMode::QuickLook {
            return None;
        }
        let alpha = ov.anim.value(Instant::now()).clamp(0.0, 1.0);
        if alpha <= 0.001 {
            return None;
        }
        let dark = self.palette.is_dark;
        if self.preview_media_is_video(ov.index) {
            // 视频快看保留既有卡片单块圆角孔。
            let (x, y, w, h) =
                crate::ui::overlay::quicklook_card_rect(self.viewport_w, self.viewport_h);
            return Some(quicklook_glass::BlurFrame {
                holes: vec![quicklook_glass::BlurHole::rounded(
                    x,
                    y,
                    w,
                    h,
                    quicklook_glass::CARD_RADIUS as f32,
                )],
                alpha,
                dark,
                desaturate: false,
                holes_top_left: false,
            });
        }
        // 静态图片快看：整窗柔化 + 轻去饱和，主图与四周控件用渲染帧写回的保护孔挖空。
        if ov.quicklook_glass.holes.is_empty() {
            return None;
        }
        Some(quicklook_glass::BlurFrame {
            holes: ov.quicklook_glass.holes.clone(),
            alpha,
            dark,
            desaturate: true,
            holes_top_left: true,
        })
    }

    /// 能拿到 window 的预览入口：先抓当前软件画面，再打开 QuickLook。
    pub fn open_preview_with_window(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let backdrop = quicklook_blur::capture(window);
        self.open_preview(ix, cx);
        self.replace_quicklook_backdrop(backdrop);
    }

    pub fn open_preview(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.clear_quicklook_backdrop();
        if self.collection.items.is_empty() {
            return;
        }
        self.dismiss_transient_overlays();
        // 打开覆盖层属于表面切换：清空旧表面可见保护区并解除旧主图钉住。
        self.clear_protected_thumb_paths(cx);
        self.unpin_preview_visible(cx);
        self.collection.space_hold_opened_at = None;
        let idx = ix.min(self.collection.items.len() - 1);
        let key = self
            .collection
            .items
            .get(idx)
            .map(|it| format!("g:{}", it.id));
        let origin_rect = key.as_deref().and_then(|k| {
            self.navigation
                .tile_rects
                .get_visible(k, self.viewport_w, self.viewport_h)
        });
        let resume_anim = self
            .modal
            .overlay
            .as_ref()
            .filter(|prev| {
                prev.closing
                    && prev.source == PreviewSource::Gallery
                    && key.is_some()
                    && prev.origin_item_key == key
            })
            .map(|prev| prev.anim.clone());
        let mut st = PreviewState {
            mode: PreviewMode::QuickLook,
            source: PreviewSource::Gallery,
            index: idx,
            item_id: None,
            viewer: crate::ui::image_viewer::ImageViewerState::new(),
            filmstrip: Default::default(),
            anim: resume_anim.unwrap_or_else(|| Tween::new(0.0)),
            closing: false,
            origin_rect,
            origin_item_key: origin_rect.and(key),
            switch_x: Tween::new(0.0),
            switch_alpha: Tween::new(1.0),
            prev_asset: None,
            quicklook_glass: Default::default(),
            preview_quiet_guard: None,
            detail_header_menu: None,
            detail_header_menu_focus: None,
            last_switch_at: None,
        };
        if let Some(it) = self.collection.items.get(idx) {
            st.item_id = Some(it.id.clone());
        }
        st.anim.retarget(
            1.0,
            crate::motion::PREVIEW_FLY_IN_MS,
            Curve::PreviewMove,
            Instant::now(),
        );
        self.modal.overlay = Some(st);
        if let Some(it) = self.collection.items.get(idx) {
            let id = it.id.clone();
            // 图片统一请求预览原图（只返回路径，不解码）；灯箱再按动图预算有界播放，
            // 动图原件未到前先用 1024 静态首帧缩略图。
            if it.kind == ItemKind::Image {
                let _ = self.original_for_preview(&id);
            }
        }
        self.prepare_preview_media(idx);
    }

    /// 快照正文图片灯箱入口：`src` 来自内嵌 WebView 的图片点击 IPC。
    ///
    /// 只接受当前文章 `files/` 内的静态图片（动图/越权/data:/外链一律忽略）；
    /// 渲染、缩放与遮挡语义见 `render_image_preview` 与 `OcclusionInput`。
    pub(crate) fn open_image_preview(&mut self, src: &str) -> bool {
        let Some(clip) = &self.clip_reader else {
            return false;
        };
        if clip.view_mode != ui::reader_pane::ReaderViewMode::Snapshot {
            return false;
        }
        let Some(item) = clip.item.as_ref() else {
            return false;
        };
        let Some(dir) = clip.dir.as_ref() else {
            return false;
        };
        let files_root = dir.join("files");
        if !files_root.is_dir() {
            return false;
        }
        let mount = crate::snapshot_webview::MountedSnapshot {
            item_id: item.id.clone(),
            files_root,
            source_url: item.source_url.clone(),
            video: None,
            video_generation: 0,
            allowed_file: None,
        };
        let Some(path) = crate::snapshot_webview::preview_path_for(&mount, src) else {
            return false;
        };
        let img_size = preview_pixel_size(&path);
        let anchor = ImagePreviewAnchor::Reader {
            item_id: item.id.clone(),
            mode: ui::reader_pane::ReaderViewMode::Snapshot,
        };
        let adopt_dest = crate::snapshot_webview::split_request(src)
            .filter(|(id, _)| id == &item.id)
            .map(|(_, rel)| crate::image_adopt::canonical_dest_key(&format!("files/{rel}")));
        self.open_image_preview_state(anchor, path, None, img_size, true, adopt_dest);
        true
    }

    fn open_image_preview_state(
        &mut self,
        anchor: ImagePreviewAnchor,
        path: PathBuf,
        fallback: Option<PathBuf>,
        img_size: Option<(f32, f32)>,
        focus_pending: bool,
        adopt_dest: Option<String>,
    ) {
        let initial_slide = ImagePreviewSlide {
            path: path.clone(),
            fallback: fallback.clone(),
            img_size,
            adopt_dest: adopt_dest.clone(),
        };
        let mut st = ImagePreview {
            anchor,
            adopt_dest,
            img_size,
            path,
            fallback,
            slides: vec![initial_slide],
            slide_ix: 0,
            viewer: crate::ui::image_viewer::ImageViewerState::new(),
            anim: Tween::new(0.0),
            closing: false,
        };
        self.dismiss_transient_overlays();
        st.anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, Instant::now());
        self.modal.image_preview = Some(st);
        if focus_pending {
            // WebView 隐藏后键盘焦点必须回到 GPUI，否则 Esc 关不掉灯箱。
            self.snapshot_preview_focus_pending = true;
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 从文章 `inline_images` / 阅读器探测尺寸表查已知像素尺寸，避免主线程同步读盘。
    pub(crate) fn clean_image_dims_for_dest(&self, dest: &str) -> Option<(f32, f32)> {
        let clip = self.clip_reader.as_ref()?;
        let key = dest.trim();
        if let Some(&(w, h)) = clip.image_dimensions.get(key) {
            if w > 0 && h > 0 {
                return Some((w as f32, h as f32));
            }
        }
        let item = clip.item.as_ref()?;
        item.inline_images
            .iter()
            .find(|image| image.path.trim() == key)
            .filter(|image| image.width > 0 && image.height > 0)
            .map(|image| (image.width as f32, image.height as f32))
    }

    /// 纯净阅读正文图片灯箱入口：与快照共用同一套单图预览（缩放/拖动/Esc），
    /// 本地静态图与动图原件均可打开（动图在灯箱内有界播放，静态首帧垫底）。
    pub(crate) fn open_clean_image_preview(
        &mut self,
        path: PathBuf,
        dest: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(clip) = &self.clip_reader else {
            return;
        };
        if clip.view_mode != ui::reader_pane::ReaderViewMode::Clean {
            return;
        }
        let Some(item_id) = clip.item.as_ref().map(|item| item.id.clone()) else {
            return;
        };
        let known = self.clean_image_dims_for_dest(dest);
        let fallback = preview_fallback_for(&clip.image_overrides, dest);
        let slides = self.reader_preview_slides(dest);
        self.open_reader_image_preview_state(
            ImagePreviewAnchor::Reader {
                item_id,
                mode: ui::reader_pane::ReaderViewMode::Clean,
            },
            path,
            fallback,
            known,
            Some(crate::image_adopt::canonical_dest_key(dest)),
            cx,
        );
        if let Some((slides, ix)) = slides
            && let Some(st) = &mut self.modal.image_preview
        {
            let slide = slides[ix].clone();
            st.path = slide.path;
            st.fallback = slide.fallback;
            st.img_size = slide.img_size;
            st.adopt_dest = slide.adopt_dest;
            st.slides = slides;
            st.slide_ix = ix;
        }
    }

    /// 解析同篇正文可切换的图片序列：顺序来自 `article_media_dests`，
    /// 每项复用点击入口同一套路径/回退/尺寸/入库目标解析，保证切图与点开一致。
    fn reader_preview_slides(&self, current_dest: &str) -> Option<(Vec<ImagePreviewSlide>, usize)> {
        let clip = self.clip_reader.as_ref()?;
        let item = clip.item.as_ref()?;
        let dests = crate::ui::reader_pane::social::article_media_dests(
            item,
            clip.markdown.as_deref().unwrap_or(""),
        );
        if dests.len() < 2 {
            return None;
        }
        let resolver = crate::reader_images::ReaderImageResolver::new(
            clip.dir.clone(),
            clip.image_overrides.clone(),
        );
        let wanted = crate::image_adopt::canonical_dest_key(current_dest);
        let mut slides = Vec::with_capacity(dests.len());
        let mut current_ix = None;
        for dest in &dests {
            let Some(path) = crate::reader_images::clickable_image_path(&resolver, dest) else {
                continue;
            };
            if crate::image_adopt::canonical_dest_key(dest) == wanted {
                current_ix = Some(slides.len());
            }
            let img_size = self.clean_image_dims_for_dest(dest).or_else(|| {
                if cfg!(target_family = "wasm") {
                    None
                } else {
                    preview_pixel_size(&path)
                }
            });
            slides.push(ImagePreviewSlide {
                path,
                fallback: preview_fallback_for(&clip.image_overrides, dest),
                img_size,
                adopt_dest: Some(crate::image_adopt::canonical_dest_key(dest)),
            });
        }
        let ix = current_ix?;
        (slides.len() > 1).then_some((slides, ix))
    }

    /// 同篇正文图片灯箱按 ←/→ 循环切换（首尾环绕，与快看 `preview_step` 一致）；
    /// 单图或关闭淡出期不处理。返回是否发生切换。
    pub(crate) fn image_preview_step(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let Some(st) = &mut self.modal.image_preview else {
            return false;
        };
        if st.closing {
            return false;
        }
        let Some(next) = image_preview_step_index(st.slide_ix, st.slides.len(), delta) else {
            return false;
        };
        st.slide_ix = next;
        let slide = st.slides[next].clone();
        st.path = slide.path;
        st.fallback = slide.fallback;
        st.img_size = slide.img_size;
        st.adopt_dest = slide.adopt_dest;
        st.viewer.reset_for_step();
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
        true
    }

    /// 旧版文章阅读叠层（`self.reader`）正文插图点击入口。
    pub(crate) fn open_overlay_reader_image_preview(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(item_id) = self.reader.as_ref().map(|rd| rd.id.clone()) else {
            return;
        };
        let known = if cfg!(not(target_family = "wasm")) {
            preview_pixel_size(&path)
        } else {
            None
        };
        let fallback = self.thumb_for(&item_id, 1024).or_else(|| self.thumb_for(&item_id, 512));
        self.open_reader_image_preview_state(
            ImagePreviewAnchor::ReaderOverlay { item_id },
            path,
            fallback,
            known,
            None,
            cx,
        );
    }

    fn open_reader_image_preview_state(
        &mut self,
        anchor: ImagePreviewAnchor,
        path: PathBuf,
        fallback: Option<PathBuf>,
        known: Option<(f32, f32)>,
        adopt_dest: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let img_size = known.or_else(|| {
            if cfg!(target_family = "wasm") {
                None
            } else {
                preview_pixel_size(&path)
            }
        });
        self.open_image_preview_state(anchor, path, fallback, img_size, true, adopt_dest);
        cx.notify();
    }

    /// 灯箱工具栏的「加入图库」入口：仅对当前文章真实本地配图返回目标与已知状态。
    pub(crate) fn image_preview_adopt_entry(
        &self,
    ) -> Option<(ItemId, String, Option<crate::api::ArticleImageState>)> {
        let st = self.modal.image_preview.as_ref()?;
        let ImagePreviewAnchor::Reader { item_id, mode } = &st.anchor else {
            return None;
        };
        if self.space != AppSpace::Clips {
            return None;
        }
        let clip = self.clip_reader.as_ref()?;
        if clip.view_mode != *mode {
            return None;
        }
        let dest = st.adopt_dest.as_deref()?;
        self.current_article_image_entry(item_id, dest)
    }

    /// 关闭图片灯箱：淡出后由 `tick_animations` 收尾，WebView 随遮挡解除自动复显。
    pub(crate) fn close_image_preview(&mut self) {
        if let Some(st) = &mut self.modal.image_preview {
            st.viewer.cancel_interaction();
            st.closing = true;
            st.anim
                .retarget(0.0, OVERLAY_OUT_MS, Curve::EaseIn, Instant::now());
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 快照灯箱的小图标按钮：与快看顶栏同款 28px 悬停底。
    pub(crate) fn snapshot_preview_icon_button(
        &self,
        key: &'static str,
        icon: IconName,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        div()
            .id(key)
            .w(px(28.))
            .h(px(28.))
            .rounded(px(7.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(alpha_mul(p.hover, self.hover_value(key)))
            .child(icon_el(icon, 14., p.text_secondary))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
    }

}

/// 图片灯箱循环切图下标：与快看一致首尾环绕；单图/越界/空序列返回 `None`。
pub(crate) fn image_preview_step_index(current: usize, len: usize, delta: isize) -> Option<usize> {
    if len <= 1 || delta == 0 || current >= len {
        return None;
    }
    let step = delta.signum();
    Some(((current as isize + step).rem_euclid(len as isize)) as usize)
}

/// 纯净阅读图片灯箱的静态首帧回退路径（来自阅读器预处理映射）。
pub(crate) fn preview_fallback_for(
    overrides: &std::collections::HashMap<String, PathBuf>,
    dest: &str,
) -> Option<PathBuf> {
    overrides.get(dest.trim()).cloned()
}

#[cfg(test)]
#[path = "../../tests/unit/preview_tests.rs"]
mod tests;
