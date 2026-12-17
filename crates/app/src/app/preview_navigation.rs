//! Main-window preview coordination.

use crate::palette::hex_to_hsla;
use crate::*;

impl AppView {
    /// 图库双击/Enter/胶片切换进入第 2 层内嵌详情。
    pub fn open_detail(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.space != AppSpace::Gallery || self.collection.items.is_empty() {
            return;
        }
        if self
            .collection
            .items
            .get(ix)
            .is_some_and(|item| item.origin.is_some())
        {
            return;
        }
        let idx = ix.min(self.collection.items.len() - 1);
        let Some(kind) = self.collection.items.get(idx).map(|item| item.kind) else {
            return;
        };
        if !matches!(kind, ItemKind::Image | ItemKind::Video) {
            return;
        }
        self.open_preview(idx);
        if let Some(ov) = &mut self.modal.overlay {
            ov.mode = PreviewMode::Detail;
            ov.viewer.reset_all();
        }
        self.collection.space_hold_opened_at = None;
        self.select_index(idx, false, cx);
    }

    /// 图库 Enter：图片进详情灯箱，视频进阅读栏/播放器（视频没有图片灯箱）。
    pub(crate) fn open_gallery_item(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(origin) = self
            .collection
            .items
            .get(ix)
            .and_then(|item| item.origin.clone())
        {
            self.open_external_result(&origin, window, cx);
            return;
        }
        if self.space == AppSpace::Gallery {
            self.open_detail(ix, cx);
        } else if self
            .collection
            .items
            .get(ix)
            .is_some_and(|item| item.kind == ItemKind::Video)
        {
            self.open_any(ix, window, cx);
        } else {
            self.open_detail(ix, cx);
        }
    }

    /// 空格快看入口：优先已选，其次悬停；短按保留，长按松手关闭。
    pub(crate) fn open_quicklook_from_gallery(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.space != AppSpace::Gallery || self.collection.items.is_empty() {
            return;
        }
        let idx = ix.min(self.collection.items.len() - 1);
        let Some(kind) = self.collection.items.get(idx).map(|item| item.kind) else {
            return;
        };
        if !matches!(kind, ItemKind::Image | ItemKind::Video) {
            return;
        }
        // 在浮层出现前抓当前屏幕：此时画面仍是完整图库，不是半透明浮层。
        let backdrop = quicklook_blur::capture(window);
        self.open_preview(idx);
        self.replace_quicklook_backdrop(backdrop);
        // 快看与详情共用同一个当前项：空格从悬停卡片进入时，右侧检查器一起跟上。
        self.select_index(idx, false, cx);
        self.collection.space_hold_opened_at = Some(Instant::now());
    }

    /// 立即关闭任何预览层级（切空间/切导航用，不走关闭动画）。
    pub(crate) fn dismiss_preview_immediately(&mut self) {
        self.collection.space_hold_opened_at = None;
        self.cancel_apple_tasks();
        self.stop_standalone_playback();
        // 立即关闭也必须归还当前图片资源；QuickLook 的动画关闭在 tick 里单独释放。
        // 先清 overlay 再释放：释放判定必须看到关闭后的状态（信息栏将重新展示该项）。
        let release = self.modal.overlay.take().map(|ov| ov.index);
        self.clear_quicklook_backdrop();
        if let Some(idx) = release {
            self.release_preview_image(idx);
        }
    }

    /// 灯箱当前展示的图片资源路径；真动图永远走静态缩略图。
    pub(crate) fn preview_image_path(&mut self, idx: usize) -> Option<PathBuf> {
        if self
            .modal
            .overlay
            .as_ref()
            .map(|ov| ov.source == PreviewSource::Quiet)
            .unwrap_or(false)
        {
            return None;
        }
        let (id, ext) = {
            let item = self.collection.items.get(idx)?;
            (item.id.clone(), item.ext.clone())
        };
        if let Some(path) = self.library.orig_cache.get(&id).cloned() {
            if !crate::media_sniff::is_animated_image_file(&path, &ext) {
                return Some(path);
            }
            return self.library.thumbs.get(&id, 1024);
        }
        if crate::media_sniff::ext_is_always_animated(&ext) {
            return self.library.thumbs.get(&id, 1024);
        }
        if crate::media_sniff::ext_needs_sniff(&ext) {
            // 原图未到：WebP/AVIF 先展示缩略图，原图到达后再按文件头定夺。
            return self
                .library
                .thumbs
                .get(&id, 1024)
                .or_else(|| self.library.thumbs.get(&id, 512));
        }
        self.library.orig_cache.get(&id).cloned().or_else(|| {
            self.library.thumbs.get(&id, 512)
        })
    }

    /// 静态图走原图；真动图走 1024 静态首帧。WebP/AVIF 在原图到达前先按静态
    /// 处理并触发原图请求，取到文件后按实际帧数再决定，避免一刀切打不开灯箱。
    pub(crate) fn preview_asset_state(&mut self, idx: usize) -> PreviewAssetState {
        if self
            .modal
            .overlay
            .as_ref()
            .map(|ov| ov.source == PreviewSource::Quiet)
            .unwrap_or(false)
        {
            return self.quiet_preview_asset_state(idx);
        }
        let Some((id, ext)) = self.collection.items.get(idx).map(|item| (item.id.clone(), item.ext.clone()))
        else {
            return PreviewAssetState::Placeholder;
        };
        if crate::media_sniff::ext_is_always_animated(&ext) {
            return self.animated_preview_state(&id, ext.as_str());
        }
        if let Some(err) = self.library.orig_failed.get(&id) {
            // 静态图缺原图时给「原图丢失」兜底卡；WebP/AVIF 还能退回静态缩略图。
            if !crate::media_sniff::ext_needs_sniff(&ext) {
                return PreviewAssetState::Missing(err.clone());
            }
        }
        if let Some(path) = self.library.orig_cache.get(&id).cloned() {
            if crate::media_sniff::is_animated_image_file(&path, &ext) {
                return self.animated_preview_state(&id, &ext);
            }
            // 原图可能还在后台解码出第一帧：先放大垫上图库网格已解码的 512 缩略图，
            // 解码完成后原图盖住它，点开即有画面（不额外触发 1024 缩略图的全图解码）。
            let underlay = preview_underlay(&path, self.thumb_for(&id, 512));
            return PreviewAssetState::Ready { path, underlay };
        }
        if self.fake_backend {
            return PreviewAssetState::Placeholder;
        }
        // 原图未就绪时先展示图库已有的 512 缩略图，同时只发一次原图请求。
        let thumb = self.thumb_for(&id, 512);
        if !self.library.orig_pending.contains(&id) && !self.library.orig_failed.contains_key(&id) {
            let _ = self.original_for_preview(&id);
        }
        match thumb {
            Some(path) => PreviewAssetState::Ready {
                path,
                underlay: None,
            },
            None => PreviewAssetState::Loading,
        }
    }

    /// 钉住当前预览正在显示的主图库原图（同一时刻最多一张）。
    /// 退出/切图由 `release_preview_image` 释放；动图缩略图与其他来源不钉，仍走有界 LRU。
    pub(crate) fn hold_preview_asset(&self, asset: &PreviewAssetState, cx: &mut Context<Self>) {
        let PreviewAssetState::Ready { path, .. } = asset else {
            return;
        };
        if !self.library.orig_cache.values().any(|original| original == path) {
            return;
        }
        let resource = Resource::Path(path.clone().into());
        self.library
            .image_cache
            .update(cx, |cache, _| cache.pin_visible(&resource));
    }

    /// 真动图（含按扩展名恒动图与嗅探确认的动图）：只展示 1024 静态首帧。
    fn animated_preview_state(&mut self, id: &str, ext: &str) -> PreviewAssetState {
        let _ = ext;
        if self.fake_backend {
            return PreviewAssetState::Placeholder;
        }
        if let Some(path) = self.thumb_for(id, 1024) {
            return PreviewAssetState::Ready {
                path,
                underlay: None,
            };
        }
        if self.library.thumbs.failed(id, 1024) {
            return PreviewAssetState::Missing(crate::i18n::t("动图首帧缩略图生成失败").into());
        }
        PreviewAssetState::Loading
    }

    pub(crate) fn release_preview_image(&mut self, idx: usize) {
        let Some(path) = self.preview_image_path(idx) else {
            return;
        };
        // 按操作完成后的状态判定：关闭路径必须先把 overlay 清空再调这里。
        // 信息栏将重新展示同一路径（动图/webp 的灯箱资源就是它的 1024 预览）时
        // 不能立刻释放：纹理被 drop 后下一帧整图重新解码，预览闪烁；留给 LRU 淘汰。
        let mode_after = self.modal.overlay.as_ref().map(|ov| ov.mode);
        let sel_id = self.collection.sel_item.as_ref().map(|(id, _, _)| id.as_str());
        let shown_by_inspector = self
            .collection.items
            .get(idx)
            .map(|item| item.id.clone())
            .filter(|id| inspector_shows_after_action(mode_after, id, sel_id))
            .and_then(|id| self.library.thumbs.peek(&id, 1024));
        if preview_release_allowed(shown_by_inspector.as_deref(), &path) {
            self.library.pending_image_releases.push(path);
        }
    }

    /// 图库空格/Enter 的目标：优先已选，其次悬停卡片。
    pub(crate) fn gallery_target_index(&self) -> Option<usize> {
        self.collection.selection
            .first()
            .and_then(|id| self.collection.items.iter().position(|item| &item.id == id))
            .or(self.collection.hovered_gallery_item)
            .filter(|ix| *ix < self.collection.items.len())
    }

    /// Ctrl/Cmd+0：在适应窗口与实际大小之间切换。
    pub(crate) fn toggle_preview_actual(&mut self) {
        self.overlay_toggle_actual();
    }

    /// Quiet 图片预览资源：静态格式直接用原图，动图与 GPUI 不一定能解码的格式用静态缩略图。
    pub(crate) fn quiet_preview_asset_state(&mut self, idx: usize) -> PreviewAssetState {
        let Some(image) = self.quiet.flat.get(idx).cloned() else {
            return PreviewAssetState::Placeholder;
        };
        if image.is_apple_photo() {
            return self.quiet_apple_preview_state(idx);
        }
        let Some(root) = self.quiet.item_root(idx) else {
            return PreviewAssetState::Missing(crate::i18n::t("外部仓库目录当前不可用").into());
        };
        let abs = image.abs_path(&root);
        if !abs.is_file() {
            return PreviewAssetState::Missing(crate::i18n::tf("图片文件不存在：{}", &[("0", format!("{}", abs.display()))]));
        }
        if !quiet_needs_static_thumb(&image.ext()) {
            let underlay = self.quiet.thumbs.get(&(abs.clone(), 512));
            return PreviewAssetState::Ready { path: abs, underlay };
        }
        let key1024 = (abs.clone(), 1024);
        if let Some(big) = self.quiet.thumbs.get(&key1024) {
            return PreviewAssetState::Ready {
                path: big,
                underlay: None,
            };
        }
        if let Some(small) = self.quiet.thumbs.get(&(abs.clone(), 512)) {
            // 1024 还在后台生成：先把 512 顶上来，随之请求高清图。
            self.quiet.thumbs.request_pinned(&key1024, &self.bg);
            return PreviewAssetState::Ready {
                path: small,
                underlay: None,
            };
        }
        if self.quiet.thumbs.failed(&(abs.clone(), 512))
            && self.quiet.thumbs.failed(&key1024)
        {
            return PreviewAssetState::Missing(crate::i18n::t("这张 Quiet 图片暂时无法解码").into());
        }
        self.quiet.thumbs.request_pinned(&key1024, &self.bg);
        PreviewAssetState::Loading
    }

    /// 当前预览的来源（主图库 / Quiet 只读仓库）。
    pub(crate) fn preview_source(&self) -> PreviewSource {
        self.modal
            .overlay
            .as_ref()
            .map(|ov| ov.source)
            .unwrap_or_default()
    }

    /// 当前预览序列长度。
    pub(crate) fn preview_len(&self) -> usize {
        match self.preview_source() {
            PreviewSource::Gallery => self.collection.items.len(),
            PreviewSource::Quiet => self.quiet.flat.len(),
        }
    }

    /// 当前预览标题：主图库用条目标题，Quiet 用文件名。
    pub(crate) fn preview_title(&self, ix: usize) -> String {
        match self.preview_source() {
            PreviewSource::Gallery => self
                .collection
                .items
                .get(ix)
                .map(|item| item.title.clone())
                .unwrap_or_default(),
            PreviewSource::Quiet => self
                .quiet
                .flat
                .get(ix)
                .map(|image| image.name.clone())
                .unwrap_or_default(),
        }
    }

    /// 预览画布使用的像素宽高（Quiet 读不到尺寸时按 1:1 兜底）。
    pub(crate) fn preview_dims(&self, ix: usize) -> (f32, f32) {
        match self.preview_source() {
            PreviewSource::Gallery => self
                .collection
                .items
                .get(ix)
                .map(|item| (item.width.max(1) as f32, item.height.max(1) as f32))
                .unwrap_or((1.0, 1.0)),
            PreviewSource::Quiet => self
                .quiet
                .flat
                .get(ix)
                .map(crate::quiet_preview_dims)
                .unwrap_or((1.0, 1.0)),
        }
    }

    /// 预览占位底色（Quiet 没有主色板，用淡底色）。
    pub(crate) fn preview_placeholder_colors(&self, ix: usize) -> (Hsla, Hsla) {
        let p = self.palette;
        match self.preview_source() {
            PreviewSource::Gallery => {
                let c0 = self
                    .collection
                    .items
                    .get(ix)
                    .and_then(|item| item.palette.first())
                    .map(|c| hex_to_hsla(c))
                    .unwrap_or(p.subtle);
                let c1 = self
                    .collection
                    .items
                    .get(ix)
                    .and_then(|item| item.palette.get(2))
                    .map(|c| hex_to_hsla(c))
                    .unwrap_or(c0);
                (c0, c1)
            }
            PreviewSource::Quiet => (p.subtle, p.subtle),
        }
    }

    /// 「定位文件」目标：主图库走条目 ID，Quiet 走绝对路径（只读，不写库）。
    pub(crate) fn preview_reveal_target(&self, ix: usize) -> Option<PreviewReveal> {
        match self.preview_source() {
            PreviewSource::Gallery => self
                .collection
                .items
                .get(ix)
                .map(|item| PreviewReveal::Item(item.id.clone())),
            PreviewSource::Quiet => {
                let root = self.quiet.item_root(ix)?;
                self.quiet
                    .flat
                    .get(ix)
                    .map(|image| PreviewReveal::Path(image.abs_path(&root)))
            }
        }
    }

    /// 在文件管理器中定位预览目标。
    pub(crate) fn reveal_preview_target(&mut self, target: PreviewReveal) {
        match target {
            PreviewReveal::Item(id) => {
                self.bg.send(crate::bg::Job::RevealInFinder(id));
            }
            PreviewReveal::Path(path) => {
                self.bg.send(crate::bg::Job::RevealPath { path });
            }
        }
    }

    /// Quiet 图片单击选中：同步右侧信息栏；缩略图只读信息由 quiet 选中态提供。
    pub(crate) fn select_quiet_index(&mut self, ix: usize) {
        let Some(key) = self.quiet.item_key(ix) else {
            return;
        };
        self.quiet.selection = vec![key.clone()];
        self.quiet.anchor_rel = Some(key);
    }

    /// Quiet 图库双击：进入与主图库同源的正式详情工作区。
    pub(crate) fn open_quiet_detail(&mut self, ix: usize, cx: &mut Context<Self>) {
        if !self.quiet_gallery_active() {
            return;
        }
        let Some(image) = self.quiet.flat.get(ix).cloned() else {
            return;
        };
        self.open_quiet_preview_state(ix, PreviewMode::Detail, &image);
        self.select_quiet_index(ix);
        cx.notify();
    }

    /// Quiet 图库空格快看：抓当前软件画面作毛玻璃背景，再打开透明浮层。
    pub(crate) fn open_quiet_quicklook(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.quiet_gallery_active() {
            return;
        }
        let Some(image) = self.quiet.flat.get(ix).cloned() else {
            return;
        };
        let backdrop = quicklook_blur::capture(window);
        self.open_quiet_preview_state(ix, PreviewMode::QuickLook, &image);
        self.replace_quicklook_backdrop(backdrop);
        self.select_quiet_index(ix);
        self.collection.space_hold_opened_at = Some(Instant::now());
        cx.notify();
    }

    fn open_quiet_preview_state(
        &mut self,
        ix: usize,
        mode: PreviewMode,
        image: &fullfold_core::quiet_gallery::QuietImage,
    ) {
        // 进入快看 / 详情后暂停当前屏自动补图；单张手动预览继续推进。
        self.cancel_apple_auto_requests();
        self.dismiss_transient_overlays();
        self.clear_quicklook_backdrop();
        let (w, h) = crate::quiet_preview_dims(image);
        let mut st = PreviewState {
            mode,
            source: PreviewSource::Quiet,
            index: ix,
            item_id: None,
            viewer: crate::ui::image_viewer::ImageViewerState::new(),
            filmstrip: Default::default(),
            anim: Tween::new(0.0),
            closing: false,
        };
        st.anim
            .retarget(1.0, OVERLAY_IN_MS, Curve::EaseOut, Instant::now());
        self.modal.overlay = Some(st);
        self.prepare_preview_media(ix);
        let _ = (w, h);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    pub fn preview_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.preview_len();
        if n == 0 {
            return;
        }
        if self.preview_source() == PreviewSource::Quiet {
            let step = if delta >= 0 { 1isize } else { -1isize };
            let next = if let Some(ov) = &mut self.modal.overlay {
                ov.index = ((ov.index as isize + step).rem_euclid(n as isize)) as usize;
                ov.viewer.reset_for_step();
                ov.index
            } else {
                return;
            };
            if let Some(key) = self.quiet.item_key(next) {
                self.quiet.selection = vec![key.clone()];
                self.quiet.anchor_rel = Some(key);
            }
            self.prepare_preview_media(next);
            cx.notify();
            return;
        }
        let step = if delta >= 0 { 1isize } else { -1isize };
        let old_idx = self.modal.overlay.as_ref().map(|ov| ov.index);
        let new_idx = if let Some(ov) = &mut self.modal.overlay {
            let mut candidate = ov.index;
            for _ in 0..n {
                candidate = ((candidate as isize + step).rem_euclid(n as isize)) as usize;
                if self
                    .collection.items
                    .get(candidate)
                    .is_some_and(|i| matches!(i.kind, ItemKind::Image | ItemKind::Video))
                {
                    break;
                }
            }
            ov.index = candidate;
            ov.viewer.reset_for_step();
            candidate
        } else {
            return;
        };
        // 左右切图保留当前冻结背景，避免瞬间跳回纯色遮罩；只在关闭/尺寸变化时释放。
        let new_id = self.collection.items.get(new_idx).map(|item| item.id.clone());
        if let Some(ov) = &mut self.modal.overlay {
            ov.item_id = new_id;
        }
        if let Some(old) = old_idx.filter(|old| *old != new_idx) {
            self.release_preview_image(old);
        }
        // 同步更新主画廊选区，关闭预览后直接停留在最后看到的那张
        self.select_index(new_idx, false, cx);
        if let Some(it) = self.collection.items.get(new_idx).cloned() {
            let id = it.id.clone();
            if let Some(ov) = &mut self.modal.overlay {
                ov.viewer.reset_for_step();
            }
            // 真动图（按扩展名恒动图）不取原图；WebP/AVIF 取原图后按文件头定夺。
            if it.kind == ItemKind::Image && !crate::media_sniff::ext_is_always_animated(&it.ext) {
                let _ = self.original_for_preview(&id);
            }
        }
        self.prepare_preview_media(new_idx);
    }

    /// 预览中删除当前素材：GPUI 快捷键与 WebView 转发共用同一条路径。
    ///
    /// - 回收站里删除是彻底清除，先走确认弹窗；
    /// - 普通视图删除后停在原位置（下一条顶上来），最后一条回退上一条，删空则关预览。
    pub(crate) fn delete_current_preview_item(&mut self, cx: &mut Context<Self>) {
        let Some(ov) = self.modal.overlay.as_ref() else {
            return;
        };
        self.collection.space_hold_opened_at = None;
        let ov_idx = ov.index;
        let mode = ov.mode;
        let Some(id) = self.collection.items.get(ov_idx).map(|i| i.id.clone()) else {
            return;
        };
        if self.navigation.nav == NavSel::Trash {
            self.close_preview();
            self.open_confirm_purge_dialog(vec![id], cx);
            return;
        }
        let previewable: Vec<bool> = self
            .collection.items
            .iter()
            .map(|i| matches!(i.kind, ItemKind::Image | ItemKind::Video))
            .collect();
        let target = preview_target_after_removal(ov_idx, &previewable);
        match target {
            Some(target) => {
                // 目标项此刻还在删除前的列表里：位于删除位之后就再 +1。
                let source = if target >= ov_idx { target + 1 } else { target };
                self.open_preview(source);
                // 预扣：`Msg::Query` 刷新后目标项正好落在 `target`，不会二次偏移。
                // 目标项此刻还在删除前的列表里（source）；选中它的稳定 ID，
                // 等 Msg::Query 回来后按 ID 对齐，绝不能先选中待删的 A。
                let target_id = self.collection.items.get(source).map(|item| item.id.clone());
                if let Some(ov) = self.modal.overlay.as_mut() {
                    ov.mode = mode;
                    // 查询回来前 source 仍是列表里真实存在的那一项；预扣 target 会
                    // 让这一帧渲染到待删的 A 上。等 Query 按 ID 对齐后再更新下标。
                    ov.index = source;
                    ov.item_id = target_id.clone();
                }
                if let Some(id) = target_id {
                    self.collection.selection = vec![id];
                    self.collection.anchor_ix = Some(target);
                    self.load_selection();
                }
                self.scroll_index_into_view(target);
                cx.notify();
            }
            None => self.close_preview(),
        }
        self.request_trash(vec![id], cx);
    }

    pub fn close_preview(&mut self) {
        self.cancel_viewer_interactions();
        self.collection.space_hold_opened_at = None;
        self.cancel_apple_tasks();
        self.stop_standalone_playback();
        let detail = self
            .modal.overlay
            .as_ref()
            .map(|ov| ov.mode == PreviewMode::Detail)
            .unwrap_or(false);
        if detail {
            // 详情是内嵌工作区，没有浮层动画；立刻恢复图库，避免中间区闪一帧。
            // 先清 overlay 再释放：释放判定必须看到关闭后的状态（信息栏将重新展示该项）。
            let release = self.modal.overlay.take().map(|ov| ov.index);
            self.clear_quicklook_backdrop();
            if let Some(idx) = release {
                self.release_preview_image(idx);
            }
        } else if let Some(ov) = &mut self.modal.overlay {
            ov.viewer.cancel_interaction();
            ov.closing = true;
            let now = Instant::now();
            ov.anim.retarget(0.0, OVERLAY_OUT_MS, Curve::EaseIn, now);
        }
    }

    // ---------- 文章卡与阅读页 ----------

    /// 双击/回车入口：剪藏模式下打开右栏阅读（图片进全屏灯箱）；图库模式走大图预览。
    /// 视频条目进阅读区的播放面板，绝不送进图片灯箱。
    pub fn open_any(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.space == AppSpace::Clips {
            if let Some(it) = self.collection.items.get(ix).cloned() {
                if matches!(it.kind, ItemKind::Article | ItemKind::Video) {
                    self.open_clip_in_pane(it.id, cx);
                } else {
                    self.open_preview_with_window(ix, window);
                }
            }
            return;
        }
        if self.space == AppSpace::Gallery {
            if self
                .collection
                .items
                .get(ix)
                .is_some_and(|item| matches!(item.kind, ItemKind::Image | ItemKind::Video))
            {
                self.open_detail(ix, cx);
                return;
            }
        }
        match self.collection.items.get(ix).map(|it| it.kind) {
            Some(ItemKind::Article) => self.open_reader(ix),
            Some(ItemKind::Video) => self.open_clip_in_pane(self.collection.items[ix].id.clone(), cx),
            _ => self.open_preview_with_window(ix, window),
        }
    }

}
