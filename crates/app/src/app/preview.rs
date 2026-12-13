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

    /// 原生虚化的显示条件与卡片矩形：仅快看、玻璃开关开启、入场动画可见时。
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
        Some(quicklook_glass::BlurFrame {
            card: crate::ui::overlay::quicklook_card_rect(self.viewport_w, self.viewport_h),
            alpha,
            dark: self.palette.is_dark,
        })
    }

    /// 能拿到 window 的预览入口：先抓当前软件画面，再打开 QuickLook。
    pub fn open_preview_with_window(&mut self, ix: usize, window: &mut Window) {
        let backdrop = quicklook_blur::capture(window);
        self.open_preview(ix);
        self.replace_quicklook_backdrop(backdrop);
    }

    pub fn open_preview(&mut self, ix: usize) {
        self.clear_quicklook_backdrop();
        if self.collection.items.is_empty() {
            return;
        }
        self.collection.space_hold_opened_at = None;
        let idx = ix.min(self.collection.items.len() - 1);
        let mut st = PreviewState {
            mode: PreviewMode::QuickLook,
            index: idx,
            item_id: None,
            zoom: 1.0,
            pan: point(px(0.), px(0.)),
            drag: None,
            dragged: false,
            actual: false,
            anim: Tween::new(0.0),
            closing: false,
        };
        if let Some(it) = self.collection.items.get(idx) {
            st.item_id = Some(it.id.clone());
        }
        st.anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, Instant::now());
        self.modal.overlay = Some(st);
        if let Some(it) = self.collection.items.get(idx) {
            let id = it.id.clone();
            // 真动图原图会把全部帧解码进内存（数百 MB 起），灯箱只用静态 1024 缩略图；
            // WebP/AVIF 先取原图，随后按文件头判断是静态图还是动图。
            if !crate::media_sniff::ext_is_always_animated(&it.ext) {
                let _ = self.original_for_preview(&id);
            }
        }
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
            video: None,
        };
        let Some(path) = crate::snapshot_webview::preview_path_for(&mount, src) else {
            return false;
        };
        let mut st = ImagePreview {
            anchor: ImagePreviewAnchor::Reader {
                item_id: item.id.clone(),
                mode: ui::reader_pane::ReaderViewMode::Snapshot,
            },
            img_size: preview_pixel_size(&path),
            path,
            zoom: 1.0,
            pan: point(px(0.), px(0.)),
            drag: None,
            dragged: false,
            actual: false,
            anim: Tween::new(0.0),
            closing: false,
            quiet_index: None,
            info_open: false,
        };
        st.anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, Instant::now());
        self.modal.image_preview = Some(st);
        // WebView 隐藏后键盘焦点必须回到 GPUI，否则 Esc 关不掉灯箱。
        self.snapshot_preview_focus_pending = true;
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        true
    }

    /// 纯净阅读正文图片灯箱入口：与快照共用同一套单图预览（缩放/拖动/Esc），
    /// 只接受当前文章的本地静态图片路径（动图与远程图在插件层已拦截）。
    pub(crate) fn open_clean_image_preview(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(clip) = &self.clip_reader else {
            return;
        };
        if clip.view_mode != ui::reader_pane::ReaderViewMode::Clean {
            return;
        }
        let Some(item) = clip.item.as_ref() else {
            return;
        };
        let mut st = ImagePreview {
            anchor: ImagePreviewAnchor::Reader {
                item_id: item.id.clone(),
                mode: ui::reader_pane::ReaderViewMode::Clean,
            },
            img_size: preview_pixel_size(&path),
            path,
            zoom: 1.0,
            pan: point(px(0.), px(0.)),
            drag: None,
            dragged: false,
            actual: false,
            anim: Tween::new(0.0),
            closing: false,
            quiet_index: None,
            info_open: false,
        };
        st.anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, Instant::now());
        self.modal.image_preview = Some(st);
        self.snapshot_preview_focus_pending = true;
        cx.notify();
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 关闭图片灯箱：淡出后由 `tick_animations` 收尾，WebView 随遮挡解除自动复显。
    pub(crate) fn close_image_preview(&mut self) {
        if let Some(st) = &mut self.modal.image_preview {
            st.closing = true;
            st.anim
                .retarget(0.0, OVERLAY_OUT_MS, Curve::EaseIn, Instant::now());
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// Quiet 图库图片灯箱：只读浏览，支持上一张/下一张与只读信息栏；动图走静态首帧。
    pub fn open_quiet_image_preview(&mut self, image: &fullfold_core::quiet_gallery::QuietImage) {
        if self.space != AppSpace::Gallery || !matches!(self.navigation.nav, NavSel::QuietRepo(_)) {
            return;
        }
        let index = self.quiet.flat.iter().position(|i| i.rel == image.rel);
        let Some((path, img_size)) = self.quiet_preview_media(image) else {
            return;
        };
        let mut st = ImagePreview {
            anchor: ImagePreviewAnchor::QuietGallery,
            img_size,
            path,
            zoom: 1.0,
            pan: point(px(0.), px(0.)),
            drag: None,
            dragged: false,
            actual: false,
            anim: Tween::new(0.0),
            closing: false,
            quiet_index: index,
            info_open: true,
        };
        st.anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, Instant::now());
        self.modal.image_preview = Some(st);
        self.snapshot_preview_focus_pending = true;
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// Quiet 图片的灯箱媒体路径与像素尺寸。
    ///
    /// 动图与 GPUI 不一定能解码的格式（tiff/ico/avif…）都走静态首帧缩略图；
    /// svg 由 GPUI 直接栅格化，png/jpg/bmp 直接用原图。缩略图就绪前返回 None 并排队。
    pub(crate) fn quiet_preview_media(
        &mut self,
        image: &fullfold_core::quiet_gallery::QuietImage,
    ) -> Option<(PathBuf, Option<(f32, f32)>)> {
        let original = image.abs_path(self.quiet.root.as_deref().unwrap_or_else(|| {
            std::path::Path::new(".")
        }));
        let ext = image.ext();
        let needs_thumb =
            is_animated_ext(&ext) || !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "svg" | "bmp");
        if needs_thumb {
            if let Some(big) = self.quiet.thumbs.get(&(original.clone(), 1024u32)) {
                let size = preview_pixel_size(&big);
                Some((big, size))
            } else if let Some(small) = self.quiet.thumbs.get(&(original.clone(), 512u32)) {
                let size = preview_pixel_size(&small);
                Some((small, size))
            } else {
                self.quiet.thumbs
                    .request_pinned(&(original.clone(), 512u32), &self.bg);
                self.show_notice("正在准备图片预览…".into());
                None
            }
        } else {
            let size = preview_pixel_size(&original);
            Some((original, size))
        }
    }

    /// Quiet 灯箱上一张/下一张：在平铺序列内循环，只换图片内容，保留灯箱与缩放归位。
    pub fn quiet_preview_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(st) = &self.modal.image_preview else {
            return;
        };
        if !matches!(st.anchor, ImagePreviewAnchor::QuietGallery) {
            return;
        }
        let Some(ix) = st.quiet_index else {
            return;
        };
        let n = self.quiet.flat.len();
        if n == 0 {
            return;
        }
        let step = if delta >= 0 { 1isize } else { -1isize };
        let next = ((ix as isize + step).rem_euclid(n as isize)) as usize;
        let image = self.quiet.flat[next].clone();
        let Some((path, img_size)) = self.quiet_preview_media(&image) else {
            return;
        };
        if let Some(st) = &mut self.modal.image_preview {
            st.quiet_index = Some(next);
            st.path = path;
            st.img_size = img_size;
            st.zoom = 1.0;
            st.actual = false;
            st.pan = point(px(0.), px(0.));
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 快照灯箱的小图标按钮：与快看顶栏同款 28px 悬停底。
    pub(crate) fn snapshot_preview_icon_button(
        &self,
        key: &'static str,
        icon: IconName,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let mut btn = div()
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
            .child(icon_el(icon, 14., p.text_secondary));
        #[cfg(feature = "devtools")]
        {
            let probe = match key {
                "sp:prev" => Some(self.devtools_hub.rects.quiet_prev.clone()),
                "sp:next" => Some(self.devtools_hub.rects.quiet_next.clone()),
                "sp:info" => Some(self.devtools_hub.rects.quiet_info.clone()),
                _ => None,
            };
            if let Some(slot) = probe {
                btn = btn.child(crate::devtools::rect_probe(slot));
            }
        }
        btn = btn.on_hover(cx.listener(move |this, h: &bool, _, cx| {
            this.set_hover_target(key, if *h { 1. } else { 0. });
            cx.notify();
        }));
        btn
    }

    /// Quiet 灯箱只读信息栏：名称 / 路径 / 尺寸 / 大小 / 所属文档（点击定位到文件管理器）。
    pub(crate) fn render_quiet_preview_info(
        &self,
        ix: usize,
        image: Option<&fullfold_core::quiet_gallery::QuietImage>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let _ = ix;
        let (rel, bytes, name) = image
            .map(|i| (i.rel.clone(), i.size, i.name.clone()))
            .unwrap_or_default();
        let abs = self
            .quiet.root
            .as_ref()
            .map(|root| {
                let mut path = root.clone();
                for part in rel.split('/') {
                    if !part.is_empty() {
                        path.push(part);
                    }
                }
                path
            })
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let dims = self
            .modal.image_preview
            .as_ref()
            .and_then(|st| st.img_size)
            .map(|(w, h)| format!("{w:.0} × {h:.0} px"))
            .unwrap_or_else(|| "—".to_string());
        let owner = self.quiet.owners.get(&rel).cloned();
        let owner_title = owner.as_ref().map(|doc| {
            std::path::Path::new(doc)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| doc.clone())
        });
        let owner_hover = self.hover_value("sp:owner");
        let row = |label: &str, value: AnyElement| {
            v_flex()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(crate::ui::metrics::TEXT_BADGE))
                        .text_color(p.text_tertiary)
                        .child(label.to_string()),
                )
                .child(value)
        };
        let value_style = |text: String| {
            div()
                .min_w(px(0.))
                .text_size(px(crate::ui::metrics::TEXT_CAPTION))
                .line_height(relative(crate::ui::metrics::LH_BODY))
                .text_color(p.text_secondary)
                .child(text)
        };
        let mut panel = v_flex()
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(px(232.))
            .flex_shrink_0()
            .px(px(14.))
            .py(px(12.))
            .gap(px(12.))
            .bg(p.raised)
            .border_l_1()
            .border_color(p.divider)
            .occlude()
            .child(
                div()
                    .text_size(px(crate::ui::metrics::TEXT_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child("图片信息"),
            )
            .child(row("名称", value_style(name).into_any_element()))
            .child(row("路径", value_style(abs).into_any_element()))
            .child(row("尺寸", value_style(dims).into_any_element()))
            .child(row("大小", value_style(crate::fake::fmt_size(bytes)).into_any_element()));
        let owner_value = match (&owner_title, &owner) {
            (Some(title), Some(doc)) => {
                let doc = doc.clone();
                let jump = div()
                    .id("sp:owner")
                    .min_w(px(0.))
                    .rounded(px(5.))
                    .px(px(4.))
                    .mx(px(-4.))
                    .cursor_pointer()
                    .bg(crate::palette::alpha_mul(p.hover, owner_hover))
                    .text_size(px(crate::ui::metrics::TEXT_CAPTION))
                    .text_color(p.accent)
                    .child(title.clone())
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("sp:owner", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if let Some(root) = this.quiet.root.clone() {
                            let mut path = root;
                            for part in doc.split('/') {
                                if !part.is_empty() {
                                    path.push(part);
                                }
                            }
                            this.bg.send(crate::bg::Job::RevealPath { path });
                        }
                    }));
                jump.into_any_element()
            }
            _ => value_style("未归类（没有文档引用）".to_string()).into_any_element(),
        };
        panel = panel.child(row("所属文档", owner_value));
        panel
    }

}
