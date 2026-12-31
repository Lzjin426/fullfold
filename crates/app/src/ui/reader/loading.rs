//! Reader pane loading.

use super::*;

impl AppView {
    pub fn open_clip_in_pane(&mut self, id: ItemId, cx: &mut Context<Self>) {
        // 切文章前只暂存未提交批注草稿，不静默落盘。
        self.stash_active_annotation_draft(cx);
        self.open_clip_in_pane_unflushed(id, cx);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 整页加载失败后的重试：同一 id 重新拉取文章与图片，期间显示载入态。
    pub fn retry_clip_reader(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.clip_reader.as_ref().map(|c| c.id.clone()) else {
            return;
        };
        if let Some(clip) = &mut self.clip_reader {
            clip.error = None;
            clip.loading = true;
        }
        self.bg.send(Job::ArticleFull(id.clone()));
        let _ = self.original_for_preview(&id);
        cx.notify();
    }

    /// 打开剪藏要定位的词：面板正文命中优先，其次当前就地搜索词。
    pub(super) fn take_clip_find(&mut self) -> Option<String> {
        self.navigation.pending_panel_find.take().or_else(|| {
            if self.navigation.search_open && !self.navigation.search_text.trim().is_empty() {
                Some(self.navigation.search_text.trim().to_string())
            } else {
                None
            }
        })
    }

    pub(crate) fn open_clip_in_pane_unflushed(&mut self, id: ItemId, cx: &mut Context<Self>) {
        let find = self.take_clip_find();
        let highlight = self.navigation.pending_panel_highlight.take();
        if self.clip_reader.as_ref().is_some_and(|c| c.id == id) {
            // 已在看的就是这篇：只补一次定位，不重载正文。
            if let Some(clip) = &mut self.clip_reader {
                if highlight.is_some() {
                    clip.pending_highlight = highlight.clone();
                }
            }
            if let Some(query) = find {
                if let Some(clip) = &mut self.clip_reader {
                    clip.pending_find = Some(query);
                }
                self.reveal_clip_find(cx);
            }
            if highlight.is_some()
                && self.clip_reader.as_ref().is_some_and(|c| c.tv_state.is_some())
            {
                self.reveal_pending_highlight(cx);
            }
            return;
        }
        // 切到别的文章即取代尚未提交的独立窗快照偏好。
        self.navigation.pending_reader_snapshot = None;
        crate::boot_perf::article_open_begin();
        // 切文章立即取消上一篇在飞的全文翻译，迟到回包按文章键/请求号丢弃。
        self.translation.reader.cancel_in_flight();
        // 切文章会条件卸载顶栏按钮，复位悬停意图，避免旧气泡残留。
        self.hover_intent.reset();
        // 切文章作废快照页内一次性配图菜单与挑选配图浮层。
        self.image_adopt_flow.snapshot_menu = None;
        self.clip_images.pick = None;
        // 切文章立刻卸载原位活跃视频（缓存的 resume_sec 保留）。
        self.video.deactivate_video();
        // 换文章必须关闭并清空页内查找；同一篇的重复点击保持查找条不动。
        if find_closes_on_open(self.clip_reader.as_ref().map(|c| &c.id), &id) {
            self.close_reader_find_silent(cx);
        }
        // 关键：切换期间不丢弃上一篇已加载的内容。旧 item / 正文 / 顶栏 / 底部归类栏
        // 原样留在屏幕上，等新条目数据（含图片预处理）就绪后一次性原子替换；
        // 否则底部 38px 归类栏会消失再出现、顶栏「打开原文」也会闪断导致相邻按钮横移。
        match &mut self.clip_reader {
            Some(clip) => {
                clip.id = id.clone();
                clip.loading = true;
                clip.error = None;
                clip.snapshot_pending = false;
                // 只清掉属于上一篇的临时编辑态；展示用字段（item/markdown/tv_state/
                // dir/snapshot/image_overrides/view_mode）全部保留。
                clip.tag_input = None;
                clip.hl_history = HighlightHistory::default();
                clip.bottom_folder_open = false;
                clip.bottom_tags_expanded = false;
                clip.clear_annotation_transients();
                clip.image_adopt = crate::image_adopt::ImageAdoptState::default();
                clip.social_deck_expanded = false;
                clip.pending_image_focus = None;
                clip.pending_highlight = highlight.clone();
                clip.focused_image_dest = None;
                clip.template_state = TemplateViewState::default();
                clip.active_hl_color = self.settings.reader_hl_color.clone();
                clip.active_hl_style =
                    fullfold_core::highlight::HighlightStyle::from_wire(Some(
                        &self.settings.reader_hl_style,
                    ));
            }
            None => {
                let mut clip = ClipReaderState::loading(id.clone());
                clip.pending_highlight = highlight.clone();
                clip.active_hl_color = self.settings.reader_hl_color.clone();
                clip.active_hl_style = fullfold_core::highlight::HighlightStyle::from_wire(
                    Some(&self.settings.reader_hl_style),
                );
                self.clip_reader = Some(clip);
            }
        }
        if let Some(query) = find {
            if let Some(clip) = &mut self.clip_reader {
                clip.pending_find = Some(query);
            }
        }
        self.bg.send(Job::ArticleFull(id.clone()));
        let _ = self.original_for_preview(&id);
    }

    /// 新条目（含正文与图片映射）就绪后，一次性替换当前展示内容。
    ///
    /// 返回 `false` 表示结果已过期（用户已切到别的条目），调用方直接丢弃。
    /// 旧正文的图片纹理只在这一刻交还有界缓存——切条目时就释放会让保留展示的
    /// 上一篇正文瞬间变空白。
    pub(super) fn commit_reader_article(
        &mut self,
        id: ItemId,
        item: Item,
        dir: Option<PathBuf>,
        snapshot: Option<PathBuf>,
        snapshot_available: bool,
        markdown: Option<String>,
        image_overrides: HashMap<String, PathBuf>,
        image_dimensions: HashMap<String, (u32, u32)>,
        social_thumbs: HashMap<String, PathBuf>,
        error: Option<String>,
        video: Option<crate::bg::ReaderVideoState>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.clip_reader.as_ref().map(|c| &c.id) != Some(&id) {
            return false;
        }
        let prefer_snapshot = self
            .navigation
            .pending_reader_snapshot
            .take()
            .is_some_and(|target| target == id);
        let is_article = item.kind == ItemKind::Article;
        let template_state = TemplateViewState::for_template(item.template.as_ref());
        let default_snapshot = is_article
            && self.settings.reader_default_mode == "snapshot"
            && (snapshot.is_some() || snapshot_available);
        let same_item_refresh = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.item.as_ref())
            .is_some_and(|old| old.id == id);
        if same_item_refresh {
            self.queue_reader_image_releases_without_avatars();
        } else {
            self.queue_reader_image_releases();
        }
        self.video.deactivate_video();
        let Some(clip) = self.clip_reader.as_mut() else {
            return false;
        };
        clip.item = Some(item);
        clip.template_state = template_state;
        clip.dir = dir;
        clip.snapshot = snapshot;
        clip.snapshot_available = snapshot_available || clip.snapshot.is_some();
        clip.snapshot_pending = false;
        clip.markdown = markdown;
        clip.video = video;
        clip.image_overrides = image_overrides;
        clip.image_dimensions = image_dimensions;
        clip.social_thumbs = social_thumbs;
        clip.tv_extensions = None;
        clip.ext_width = None;
        clip.error = error;
        clip.quarantine = None;
        clip.loading = false;
        clip.tv_state = None;
        clip._tv_sub = None;
        // 切文后旧头部高度/目录滚动位置作废，等新排版探针回填避免首帧错位。
        clip.toc_head_h.set(0.0);
        clip.toc_body_h.set(0.0);
        clip.toc_scroll = gpui_kit::ScrollHandle::new();
        clip.toc_scroll_anchor = None;
        clip.toc_reset();
        clip.clear_annotation_transients();
        clip.image_adopt = crate::image_adopt::ImageAdoptState::default();
        clip.social_media_ix = 0;
        clip.social_deck_expanded = false;
        // 与旧行为一致：切到新条目统一落回纯净阅读；独立窗显式偏好或顶栏快照入口另行打开。
        // 309 lazy 快照：路径尚未校验时 snapshot=None 但 snapshot_available=true，仍须保留偏好。
        let want_snapshot =
            default_snapshot || (prefer_snapshot && clip.snapshot_available);
        clip.view_mode = if want_snapshot {
            ReaderViewMode::Snapshot
        } else {
            ReaderViewMode::Clean
        };
        self.image_adopt_flow.snapshot_menu = None;
        // 文章复位不带动画：滑块直接落到默认模式，不从上一次的旧相位滑过来。
        self.presentation
            .reader_seg_slide
            .jump(if want_snapshot { 1.0 } else { 0.0 });
        let body_bytes = if clip.item.as_ref().is_some_and(|i| i.kind == ItemKind::Article) {
            clip.markdown.as_ref().map(|m| m.len()).unwrap_or(0)
        } else {
            0
        };
        crate::boot_perf::article_open_content_ready(body_bytes);
        // 异步切到非文章（图片 / 视频）时页内查找已不适用：立即收口，
        // 避免正文换了、查找态还挂着，回到文章时旧词突然复活。
        if !is_article {
            self.close_reader_find_silent(cx);
        }
        if is_article {
            let request = self.clip_reader.as_ref().and_then(|clip| {
                let item = clip.item.as_ref()?;
                if item.id != id || item.kind != ItemKind::Article {
                    return None;
                }
                let dests =
                    crate::image_adopt::article_image_dests(item, clip.markdown.as_deref());
                (!dests.is_empty()).then(|| (item.id.clone(), dests))
            });
            if let Some((article_id, dests)) = request {
                self.request_article_image_statuses(article_id, dests, cx);
            }
            if let Some(md) = self.clip_reader.as_ref().and_then(|c| c.markdown.clone()) {
                self.translation_prepare_for_article(&id, &md, cx);
            }
        }
        true
    }

    /// 加载失败：清空展示内容并落到错误态。
    pub(super) fn fail_reader_article(
        &mut self,
        id: ItemId,
        message: String,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.clip_reader.as_ref().map(|c| &c.id) != Some(&id) {
            return false;
        }
        self.queue_reader_image_releases();
        self.video.deactivate_video();
        let Some(clip) = self.clip_reader.as_mut() else {
            return false;
        };
        clip.item = None;
        clip.dir = None;
        clip.snapshot = None;
        clip.snapshot_available = false;
        clip.snapshot_pending = false;
        clip.markdown = None;
        clip.video = None;
        clip.image_overrides.clear();
        clip.image_dimensions.clear();
        clip.tv_extensions = None;
        clip.ext_width = None;
        clip.tv_state = None;
        clip._tv_sub = None;
        clip.error = Some(crate::error_copy::humanize(&message));
        clip.quarantine = None;
        clip.loading = false;
        clip.template_state = TemplateViewState::default();
        clip.view_mode = ReaderViewMode::Clean;
        self.presentation.reader_seg_slide.jump(0.0);
        // 整页加载失败：正文已不可用，查找条连同命中状态一并收口。
        self.close_reader_find_silent(cx);
        self.translation.reader = Default::default();
        self.translation.sel = Default::default();
        true
    }

    pub fn apply_article_full(
        &mut self,
        id: ItemId,
        item_res: std::result::Result<Item, String>,
        dir: Option<PathBuf>,
        markdown: Option<std::result::Result<String, String>>,
        snapshot: Option<PathBuf>,
        snapshot_available: bool,
        quarantine: Option<fullfold_core::QuarantineReason>,
        video: Option<crate::bg::ReaderVideoState>,
        cx: &mut Context<Self>,
    ) {
        if self.clip_reader.as_ref().map(|c| &c.id) != Some(&id) {
            return;
        }
        let mut item = match item_res {
            Ok(item) => item,
            Err(e) => {
                if self.fail_reader_article(id, e, cx) {
                    cx.notify();
                }
                return;
            }
        };

        // 打开即自动标记为已读（Cubox 标准体验）。先改在条目副本上，
        // 后续提交时不会被补丁回包把已读状态顶回去。
        if !item.read {
            item.read = true;
            self.set_read_for(vec![id.clone()], true, false, cx);
        }

        if item.kind == ItemKind::Video {
            // 纯视频条目与图文文章统一走正文流原位视频块：备注作为正文，v0 自动前置。
            let note_md = item.note.trim().to_string();
            if self.commit_reader_article(
                id.clone(),
                item,
                dir,
                snapshot,
                false,
                Some(note_md),
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
                None,
                video,
                cx,
            ) {
                self.rebuild_clip_text_view(cx);
                self.consume_pending_video_jump(&id, cx);
                cx.notify();
            }
            return;
        }

        if item.kind != ItemKind::Article {
            if self.commit_reader_article(
                id.clone(),
                item,
                dir,
                snapshot,
                false,
                None,
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
                None,
                video,
                cx,
            ) {
                cx.notify();
            }
            return;
        }

        if let Some(reason) = quarantine {
            if self.commit_reader_article(
                id.clone(),
                item,
                dir,
                None,
                false,
                None,
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
                None,
                video,
                cx,
            ) {
                if let Some(clip) = self.clip_reader.as_mut() {
                    clip.quarantine = Some(reason);
                    clip.markdown = None;
                    clip.snapshot = None;
                    clip.snapshot_available = false;
                    clip.snapshot_pending = false;
                }
                self.close_reader_find_silent(cx);
                self.translation.reader = Default::default();
                self.translation.sel = Default::default();
                cx.notify();
            }
            return;
        }

        let markdown = match markdown {
            Some(Ok(md)) => md,
            Some(Err(e)) => {
                if self.commit_reader_article(
                    id,
                    item,
                    dir,
                    snapshot,
                    false,
                    None,
                    HashMap::new(),
                    HashMap::new(),
                    HashMap::new(),
                    Some(e),
                    video,
                    cx,
                ) {
                    cx.notify();
                }
                return;
            }
            None => {
                // 正常流程总会带正文；缺失时按「无正文」提交，绝不沿用上一篇正文。
                if self.commit_reader_article(
                    id,
                    item,
                    dir,
                    snapshot,
                    snapshot_available,
                    None,
                    HashMap::new(),
                    HashMap::new(),
                    HashMap::new(),
                    None,
                    video,
                    cx,
                ) {
                    self.ensure_reader_snapshot();
                    cx.notify();
                }
                return;
            }
        };

        let template_images = super::template::template_image_urls(item.template.as_ref());
        // 远程图片没有网络加载器：先记入 failed_images（正文与模板远程图合计去重），
        // 让顶部的「N 张外链图片未本地化」提示如实出现；
        // 用户已点 × 关闭过提示的条目不重新累计。
        if !item.failed_images_dismissed {
            record_remote_images(&mut item.failed_images, &markdown);
            record_remote_image_targets(&mut item.failed_images, &template_images);
        }

        let known_image_paths = known_item_image_paths(&item);
        let cache = self
            .lib
            .as_ref()
            .map(|l| crate::reader_frames::cache_dir(&l.root));
        match (dir.clone(), cache) {
            (Some(dir), Some(cache)) => {
                let plan = crate::reader_frames::plan_with_extra_images(
                    &markdown,
                    &template_images,
                    &dir,
                    &cache,
                );
                let social_dests = super::social::social_local_dests(&item, &markdown);
                let thumbs_plan =
                    crate::reader_frames::plan_social_thumbs(&social_dests, &dir, &cache);
                let social_pending = matches!(
                    thumbs_plan,
                    crate::reader_frames::SocialThumbPlan::Pending
                );
                if reader_wait_frames(&plan) || social_pending {
                    // 有动图首帧 / 超大静态图 / 迷你看板缩略图要解码：保留上一篇展示，后台处理完再原子切换。
                    self.start_reader_frames(
                        id,
                        item,
                        dir,
                        cache,
                        markdown,
                        template_images,
                        social_dests,
                        known_image_paths,
                        snapshot,
                        snapshot_available,
                        video,
                        cx,
                    );
                } else if let crate::reader_frames::HydratePlan::Ready(overrides) = plan {
                    let dims = crate::reader_frames::probe_missing_image_dimensions(
                        &markdown,
                        Some(&dir),
                        &known_image_paths,
                    );
                    let social_thumbs = match thumbs_plan {
                        crate::reader_frames::SocialThumbPlan::Ready(map) => map,
                        crate::reader_frames::SocialThumbPlan::Pending => HashMap::new(),
                    };
                    let committed = self.commit_reader_article(
                        id,
                        item,
                        Some(dir),
                        snapshot,
                        snapshot_available,
                        Some(markdown),
                        overrides,
                        dims,
                        social_thumbs,
                        None,
                        video,
                        cx,
                    );
                    if committed {
                        self.rebuild_clip_text_view(cx);
                        self.ensure_reader_snapshot();
                    }
                }
                cx.notify();
            }
            _ => {
                let dims = crate::reader_frames::probe_missing_image_dimensions(
                    &markdown,
                    dir.as_deref(),
                    &known_image_paths,
                );
                if self.commit_reader_article(
                    id,
                    item,
                    dir,
                    snapshot,
                    snapshot_available,
                    Some(markdown),
                    HashMap::new(),
                    dims,
                    HashMap::new(),
                    None,
                    video,
                    cx,
                ) {
                    self.rebuild_clip_text_view(cx);
                    self.ensure_reader_snapshot();
                }
                cx.notify();
            }
        }
        if crate::boot_perf::enabled() {
            let bytes = self
                .clip_reader
                .as_ref()
                .and_then(|c| c.markdown.as_ref())
                .map(|m| m.len())
                .unwrap_or(0);
            println!("CLIP_READY bytes={bytes} proc={}ms", crate::boot_perf::ms());
        }
    }

    /// 当前展示处于快照模式但尚未校验路径时，按需向后台请求一次公开投影校验。
    pub(crate) fn ensure_reader_snapshot(&mut self) {
        let need = self.clip_reader.as_ref().is_some_and(|clip| {
            clip.item
                .as_ref()
                .is_some_and(|item| item.kind == ItemKind::Article)
                && clip.view_mode == ReaderViewMode::Snapshot
                && clip.snapshot.is_none()
                && clip.snapshot_available
                && !clip.snapshot_pending
        });
        if !need {
            return;
        }
        let id = match &mut self.clip_reader {
            Some(clip) if !clip.snapshot_pending => {
                clip.snapshot_pending = true;
                clip.id.clone()
            }
            _ => return,
        };
        self.bg.send(Job::ArticleSnapshot(id));
    }

    /// 按需快照校验回包：安全则挂载路径（WebView 仍会逐次公开投影），隔离则切换为隔离提示。
    pub fn apply_article_snapshot(
        &mut self,
        id: ItemId,
        result: std::result::Result<fullfold_core::ArticleSnapshot, String>,
        cx: &mut Context<Self>,
    ) {
        if self.clip_reader.as_ref().map(|c| &c.id) != Some(&id) {
            return;
        }
        let (snapshot, quarantine, error) = match result {
            Ok(value) => (value.snapshot, value.quarantine, None),
            Err(error) => (None, None, Some(error)),
        };
        if let Some(reason) = quarantine {
            let Some((item, dir, video)) = self.clip_reader.as_ref().and_then(|clip| {
                Some((clip.item.clone()?, clip.dir.clone(), clip.video.clone()))
            }) else {
                return;
            };
            if self.commit_reader_article(
                id.clone(),
                item,
                dir,
                None,
                false,
                None,
                HashMap::new(),
                HashMap::new(),
                HashMap::new(),
                None,
                video,
                cx,
            ) {
                if let Some(clip) = self.clip_reader.as_mut() {
                    clip.quarantine = Some(reason);
                    clip.markdown = None;
                    clip.snapshot = None;
                    clip.snapshot_available = false;
                    clip.snapshot_pending = false;
                    clip.view_mode = ReaderViewMode::Clean;
                }
                self.presentation.reader_seg_slide.jump(0.0);
                self.close_reader_find_silent(cx);
                self.translation.reader = Default::default();
                self.translation.sel = Default::default();
                #[cfg(feature = "devtools")]
                {
                    self.dev_dirty = true;
                }
                cx.notify();
            }
            return;
        }
        let (error_notice, switch_clean) = {
            let Some(clip) = self.clip_reader.as_mut() else {
                return;
            };
            clip.snapshot_pending = false;
            if let Some(error) = error {
                let switch = clip.view_mode == ReaderViewMode::Snapshot;
                if switch {
                    clip.view_mode = ReaderViewMode::Clean;
                }
                (
                    Some(crate::i18n::tf("加载网页快照失败：{e}", &[("e", error)])),
                    switch,
                )
            } else if let Some(path) = snapshot {
                clip.snapshot = Some(path);
                clip.snapshot_available = true;
                (None, false)
            } else {
                clip.snapshot = None;
                clip.snapshot_available = false;
                let switch = clip.view_mode == ReaderViewMode::Snapshot;
                if switch {
                    clip.view_mode = ReaderViewMode::Clean;
                }
                (None, switch)
            }
        };
        if switch_clean {
            self.presentation.reader_seg_slide.jump(0.0);
        }
        if let Some(notice) = error_notice {
            self.show_notice(notice);
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 后台生成正文图片预处理映射，完成后回到 UI 线程原子提交并重建 TextView。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn start_reader_frames(
        &mut self,
        id: ItemId,
        item: Item,
        dir: PathBuf,
        cache: PathBuf,
        markdown: String,
        template_images: Vec<String>,
        social_dests: Vec<String>,
        known_image_paths: std::collections::HashSet<String>,
        snapshot: Option<PathBuf>,
        snapshot_available: bool,
        video: Option<crate::bg::ReaderVideoState>,
        cx: &mut Context<Self>,
    ) {
        let bg = cx.background_executor().clone();
        let task = cx.spawn(async move |this, cx| {
            let md_for_bg = markdown.clone();
            let dir_for_bg = dir.clone();
            let cache_for_bg = cache.clone();
            let template_for_bg = template_images.clone();
            let social_for_bg = social_dests.clone();
            let (frames, social_thumbs, dims) = bg
                .spawn(async move {
                    let frames = crate::reader_frames::hydrate_with_extra_images(
                        &md_for_bg,
                        &template_for_bg,
                        &dir_for_bg,
                        &cache_for_bg,
                    );
                    let social_thumbs = crate::reader_frames::hydrate_social_thumbs(
                        &social_for_bg,
                        &dir_for_bg,
                        &cache_for_bg,
                    );
                    let dims = crate::reader_frames::probe_missing_image_dimensions(
                        &md_for_bg,
                        Some(&dir_for_bg),
                        &known_image_paths,
                    );
                    (frames, social_thumbs, dims)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.clip_reader.as_ref().map(|c| &c.id) != Some(&id) {
                    return;
                }
                if app.commit_reader_article(
                    id.clone(),
                    item,
                    Some(dir),
                    snapshot,
                    snapshot_available,
                    Some(markdown),
                    frames,
                    dims,
                    social_thumbs,
                    None,
                    video,
                    cx,
                ) {
                    app.rebuild_clip_text_view(cx);
                    app.ensure_reader_snapshot();
                    app.consume_pending_video_jump(&id, cx);
                }
                // 首帧解码完成是「载入态 → 正文」的唯一时机，必须显式唤醒；
                // 只靠子 TextView 的观察回调会在静止窗口里漏掉这一帧。
                cx.notify();
            });
        });
        task.detach();
    }
}

/// 收集条目 `item.json` 里已带有效像素尺寸的图片路径，避免文件头重复探测。
fn known_item_image_paths(item: &Item) -> std::collections::HashSet<String> {
    let mut known = std::collections::HashSet::new();
    for img in &item.inline_images {
        let p = img.path.trim();
        if !p.is_empty() && img.width > 0 && img.height > 0 {
            known.insert(p.to_string());
        }
    }
    if let Some(cover) = item.cover.as_deref().map(str::trim).filter(|c| !c.is_empty())
        && item.width > 0
        && item.height > 0
    {
        known.insert(cover.to_string());
    }
    known
}
