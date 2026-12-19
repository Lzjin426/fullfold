//! Reader pane layout.

use super::*;

impl AppView {
    /// 阅读正文列几何：(面板宽, 内容列最大宽, 紧凑侧距, 是否紧凑, 面板左缘)。
    pub(super) fn reader_pane_geometry(&self) -> (f32, f32, f32, bool, f32) {
        let max_w = self.reader_max_w();
        let sidebar = if self.clip_focus_mode {
            0.0
        } else {
            self.chrome.sidebar_spring.value.max(0.0)
        };
        let feed = if self.clip_focus_mode {
            0.0
        } else {
            self.collection.content_w
        };
        let mut pane_w = self.reader_pane_base_width();
        // 抽屉并排时占掉右侧固定宽度；浮层模式不动正文几何（见 anno_drawer_mode）。
        if self.anno_drawer_side_by_side() {
            pane_w -= ANNO_DRAWER_W;
        }
        let compact = pane_w < COMPACT_PANE_W;
        // 窄窗只留出刻度条所需的对称侧距（刻度条贴在左缘 28px 内），
        // 目录卡展开时悬浮覆盖，不再长期挤占正文宽度。
        let side_pad = reader_side_pad(pane_w);
        // 阅读面板在窗口中的左缘（分栏分隔条净宽 0，与渲染同源）：留白点按守卫用。
        (pane_w, max_w, side_pad, compact, sidebar + feed)
    }

    /// 设置里的阅读版宽档位。
    pub(super) fn reader_max_w(&self) -> f32 {
        match self.settings.reader_width.as_str() {
            "narrow" => 620.0,
            "wide" => 880.0,
            _ => 740.0,
        }
    }

    /// 阅读面板未扣除抽屉时的宽度。与真实布局同源：信息栏宽度按弹簧当前值取
    /// （inspector.rs 以 spring.value 设宽），收起动画期间弹簧尚未归零，
    /// 若按 collapsed() 立即取 0 会把面板估宽，正文短暂变窄。
    pub(super) fn reader_pane_base_width(&self) -> f32 {
        let sidebar = if self.clip_focus_mode {
            0.0
        } else {
            self.chrome.sidebar_spring.value.max(0.0)
        };
        let feed = if self.clip_focus_mode {
            0.0
        } else {
            self.collection.content_w
        };
        let inspector = self.chrome.inspector_spring.value.max(0.0);
        crate::overlay_pos::pane_width(self.viewport_w, sidebar, feed, inspector)
    }

    /// 抽屉当前是否为并排占位（打开且未进入浮层模式）。
    pub(super) fn anno_drawer_side_by_side(&self) -> bool {
        self.clip_reader
            .as_ref()
            .map(|c| c.annotations_open && c.anno_mode != Some(AnnoDrawerMode::Overlay))
            .unwrap_or(false)
    }

    /// 每帧渲染前归一标注布局：宽屏从窄屏/快照面板自动恢复随文边注，窄屏与快照
    /// 统一使用右侧面板；返回面板当前是否打开。快照原生子窗口恒在 GPUI 层之上，固定并排。
    pub(super) fn sync_annotation_layout(&mut self, snapshot_mode: bool) -> bool {
        let pane_w = self.reader_pane_base_width();
        let fits = snapshot_mode
            || annotations::layout::margin_notes_fit(pane_w, self.reader_max_w(), reader_side_pad(pane_w));
        let Some((is_article, hl_count, ann_open, collapsed)) = self.clip_reader.as_ref().map(|clip| {
            let is_article = clip
                .item
                .as_ref()
                .map(|i| i.kind == ItemKind::Article)
                .unwrap_or(true);
            let hl_count = clip.item.as_ref().map(|i| i.highlights.len()).unwrap_or(0);
            (is_article, hl_count, clip.annotations_open, clip.margin_user_collapsed)
        }) else {
            return false;
        };
        if !is_article {
            return false;
        }
        let (mut ann_open, collapsed) =
            annotations::margin::normalize_annotation_state(snapshot_mode, fits, ann_open, collapsed);
        if !snapshot_mode && hl_count == 0 && ann_open {
            ann_open = false;
        }
        if !self.settings.reader_show_annotations {
            ann_open = false;
        }
        // 面板打开时始终占独立右栏并让正文重排：浮层覆盖会把标题/正文/图片硬裁，
        // 与信息栏同开时更明显；快照原生 WebView 也必须并排。
        let next_mode = annotation_panel_mode(ann_open);
        if let Some(clip) = &mut self.clip_reader {
            if clip.annotations_open != ann_open || clip.anno_mode != next_mode {
                if !ann_open {
                    clip.anno_palette_id = None;
                }
            }
            clip.annotations_open = ann_open;
            clip.margin_user_collapsed = collapsed;
            clip.anno_mode = next_mode;
        }
        ann_open
    }

    /// 正文实际可用的文字宽度（面板宽减去左右内边距）。
    pub(super) fn reader_content_width(&self) -> f32 {
        let (pane_w, max_w, side_pad, _, _) = self.reader_pane_geometry();
        let margin_visible = self.margin_notes_visible_for(pane_w);
        let (pad_l, pad_r) = super::annotations::layout::reader_column_pads_with_margin(
            pane_w,
            max_w,
            side_pad,
            margin_visible,
        );
        (pane_w - pad_l - pad_r).max(0.0)
    }

    /// 当前文章的正文 Markdown 扩展：公式排版 + 图片版位 + 提示块/折叠/嵌入占位 +
    /// 行内 HTML 标签载体。返回扩展与固化的内容列宽（没有可预留图片时第二项为 `None`）。
    pub(super) fn reader_markdown_extensions(
        &self,
        content_w: f32,
        weak: WeakEntity<AppView>,
    ) -> (MarkdownExtensions, Option<f32>) {
        let base = crate::math::extensions();
        let Some(clip) = &self.clip_reader else {
            return (base, None);
        };
        let sizes = crate::reader_images::reserved_sizes_for_item(
            clip.item.as_ref(),
            &clip.image_dimensions,
            content_w,
        );
        let has_sizes = !sizes.is_empty();
        let has_videos = clip
            .item
            .as_ref()
            .is_some_and(|item| !item.effective_videos().is_empty());
        let resolver = crate::reader_images::ReaderImageResolver::new(
            clip.dir.clone(),
            clip.image_overrides.clone(),
        );
        let base_url = clip.item.as_ref().and_then(|item| item.source_url.clone());
        let item_key = clip
            .item
            .as_ref()
            .map(|item| item.id.clone())
            .unwrap_or_default();
        let on_click = reader_image_click_handler(weak.clone(), resolver.clone());
        // 两个图片插件始终注册（块级居中 + 行内固定版位），保证扩展配置在
        // 宽度重建前后保持一致；纯居中也吃列宽用于无尺寸兜底。
        let extensions = base
            .plugin(
                CenteredImagePlugin::new(
                    sizes.clone(),
                    content_w,
                    resolver.clone(),
                    base_url,
                    Some(on_click.clone()),
                )
                .with_captions(self.settings.reader_show_captions)
                .with_weak(weak.clone()),
            )
            .plugin(crate::reader_images::SizedImagePlugin::new(
                sizes,
                resolver.clone(),
                Some(on_click),
            ))
            .plugin(crate::ui::reader_inline_html::InlineHtmlPlugin);
        let extensions = crate::ui::reader_blocks::register_reader_blocks(
            extensions,
            &item_key,
            resolver,
            weak,
            content_w,
        )
        // 版位随内容列宽变化：TextView 只有在 parser_revision 变化时
        // 才会对同名插件重新解析（否则沿用旧图片/视频版位）。
        .parser_revision(content_w.to_bits() as u64);
        let ext_width = if has_sizes || has_videos {
            Some(content_w)
        } else {
            None
        };
        (extensions, ext_width)
    }

    /// 内容列宽变化后按新宽度防抖重建版位扩展：扩展 revision 触发一次重解析，
    /// 块数不变，列表按锚点重测，滚动位置与正在读的内容保持不动。
    pub(super) fn maybe_reschedule_reader_width_rebuild(&mut self, content_w: f32, cx: &mut Context<Self>) {
        let Some(clip) = &mut self.clip_reader else {
            return;
        };
        if clip.tv_state.is_none() {
            return;
        }
        let Some(built_w) = clip.ext_width else {
            return;
        };
        if (content_w - built_w).abs() < 8.0 {
            return;
        }
        clip.width_rebuild_gen = clip.width_rebuild_gen.wrapping_add(1);
        let generation = clip.width_rebuild_gen;
        let bg = cx.background_executor().clone();
        let task = cx.spawn(async move |this, cx| {
            bg.timer(std::time::Duration::from_millis(180)).await;
            let _ = this.update(cx, |app, cx| {
                let stale = app.clip_reader.as_ref().map(|c| c.width_rebuild_gen)
                    != Some(generation);
                if stale {
                    return;
                }
                app.rebuild_reader_extensions(cx);
            });
        });
        task.detach();
    }

    /// 按当前内容列宽重建版位扩展（不动 TextView 本体与滚动锚）。
    pub(super) fn rebuild_reader_extensions(&mut self, cx: &mut Context<Self>) {
        if self
            .clip_reader
            .as_ref()
            .and_then(|c| c.tv_state.as_ref())
            .is_none()
        {
            return;
        }
        let content_w = self.reader_content_width();
        let weak = cx.weak_entity();
        let (extensions, ext_width) = self.reader_markdown_extensions(content_w, weak);
        if let Some(clip) = &mut self.clip_reader {
            clip.tv_extensions = Some(extensions);
            clip.ext_width = ext_width;
        }
        cx.notify();
    }

    /// 统一构造阅读器展示用 Markdown、偏移映射与目录：
    /// 首次加载与切换「首行缩进」共用，保证旧单槽前置 `<video data-ff-id="v0">` 与目录 `block_ix` 永不丢失或错位。
    pub(crate) fn build_reader_display(
        item: Option<&Item>,
        md: &str,
        reader_indent: bool,
    ) -> (String, IndentMap, Vec<TocEntry>) {
        let video_prefix = item
            .map(|it| crate::ui::reader_video::legacy_video_prefix(it, md))
            .unwrap_or_default();
        let (display, indent_map) =
            IndentMap::build_display_with_prefix(md, reader_indent, &video_prefix);
        let toc = extract_toc(&display);
        (display, indent_map, toc)
    }

    pub(crate) fn rebuild_clip_text_view(&mut self, cx: &mut Context<Self>) {
        let Some(md) = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.markdown.clone())
        else {
            cx.notify();
            return;
        };
        // 公式排版字体（KaTeX）与正文 Markdown 扩展：行内 `$…$` / 块级 `$$…$$`。
        crate::math::load_fonts(cx);
        let weak = cx.weak_entity();
        let (extensions, ext_width) =
            self.reader_markdown_extensions(self.reader_content_width(), weak);
        // 旧单槽条目（无 `<video data-ff-id=`）零迁移自动前置 `<video data-ff-id="v0">` 进正文流；
        // 前缀作为偏移 0 插入记入 IndentMap，原文与划词高亮字节偏移一字不改。
        let item_ref = self.clip_reader.as_ref().and_then(|c| c.item.as_ref());
        let (display, indent_map, toc) =
            Self::build_reader_display(item_ref, &md, self.settings.reader_indent);
        let tv = cx.new(|cx| {
            TextViewState::markdown(&display, cx).hit_testable(true)
        });
        if let Some(clip) = &mut self.clip_reader {
            clip.toc = toc;
            clip.toc_current = None;
        }
        {
            let weak = cx.weak_entity();
            tv.read(cx).list_state().set_scroll_handler(
                move |event: &gpui_kit::ListScrollEvent, _window, cx: &mut gpui_kit::App| {
                    let _ = weak.update(cx, |this: &mut AppView, cx| {
                        let has_active_video = this.video.active_video.is_some();
                        let Some(clip) = &mut this.clip_reader else {
                            return;
                        };
                        let next = clip
                            .toc
                            .iter()
                            .rposition(|entry| entry.block_ix <= event.visible_range.start);
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_toc_scroll_start = Some(event.visible_range.start);
                        }
                        if next != clip.toc_current {
                            clip.toc_current = next;
                            #[cfg(feature = "devtools")]
                            {
                                this.dev_dirty = true;
                            }
                            cx.notify();
                        } else if has_active_video {
                            // 活跃视频随滚动条拖拽 / 键盘滚页移动时立即唤醒视口裁决。
                            cx.notify();
                        }
                    });
                },
            );
        }
        // 解析提交与否决定挂载时的首次高亮同步能否命中：记下挂起态，
        // 观察回调在解析落地（渲染源与展示串一致）后再补一次同步。
        let display_for_sub = display.clone();
        let sub = cx.observe(&tv, move |this, state, cx| {
            let (is_sel, src_range, text) = {
                let s = state.read(cx);
                (s.is_selecting(), s.selected_source_range(), s.selected_text())
            };
            if let Some(clip) = &mut this.clip_reader {
                if is_sel {
                    clip.was_selecting = true;
                    clip.sync_sel_frames = 2;
                } else if let Some(range) = src_range {
                    // TextView 的源偏移落在「展示用 Markdown」上；存高亮前映射回正文偏移。
                    let source_range = clip.indent_map.to_source(range.clone());
                    let fallback = clip
                        .markdown
                        .as_deref()
                        .and_then(|m| m.get(source_range.clone()))
                        .unwrap_or("");
                    let quote = if !text.trim().is_empty() {
                        text.trim().to_string()
                    } else {
                        fallback.trim().to_string()
                    };
                    // 首行缩进是展示层效果：存进高亮 quote 前剥掉行首成对全角空格，
                    // 否则导出 Quiet / 复制批注时会带出假空格。
                    let quote = if clip.indent_map.has_indent() {
                        strip_render_indent(&quote)
                    } else {
                        quote
                    };
                    if !quote.is_empty() && source_range.start < source_range.end {
                        clip.pending_sel = Some(PendingSelection {
                            start: source_range.start,
                            end: source_range.end,
                            quote,
                        });
                    }
                    clip.was_selecting = false;
                    clip.sync_sel_frames = 1;
                } else if clip.was_selecting {
                    // 刚结束一次拖选，选区坐标可能在下一帧 paint 才写入 document，安排 2 帧后置同步。
                    clip.was_selecting = false;
                    clip.sync_sel_frames = 2;
                }
                // 注意：当外部点击导致 TextSelection 清空选区时，不在这里直接抹掉 pending_sel，
                // 避免用户刚按下高亮条按钮（MouseDown）就提前销毁浮动条与选区。
            }
            // 后台解析刚提交：补一次高亮同步，否则打开文章时既有的划词底色永远画不出来。
            let expected = this
                .clip_reader
                .as_ref()
                .and_then(|c| c.display_markdown.clone())
                .unwrap_or_else(|| display_for_sub.clone());
            let parsed_ready = this
                .clip_reader
                .as_ref()
                .is_some_and(|c| c.hl_sync_pending)
                && {
                    let s = state.read(cx);
                    highlight_resync_ready(true, s.rendered_text().source(), &expected)
                };
            if parsed_ready {
                if let Some(clip) = &mut this.clip_reader {
                    clip.hl_sync_pending = false;
                }
                this.sync_clip_highlights(cx);
                // 查找条若在正文解析前打开，同步出命中后补一次滚动定位。
                this.reveal_find_if_open(cx);
            }
            // 搜索定位：解析就绪后的任意订阅事件都重试一次；文本未就绪时自留，
            // 消费成功后 pending_find 清空，后续事件零开销。
            if this
                .clip_reader
                .as_ref()
                .is_some_and(|c| c.pending_find.is_some())
            {
                this.reveal_clip_find(cx);
            }
            if this
                .clip_reader
                .as_ref()
                .is_some_and(|c| c.pending_image_focus.is_some())
            {
                this.reveal_clip_image_focus(cx);
            }
            cx.notify();
        });
        if let Some(clip) = &mut self.clip_reader {
            clip.tv_state = Some(tv);
            clip._tv_sub = Some(sub);
            clip.tv_extensions = Some(extensions);
            clip.ext_width = ext_width;
            clip.display_markdown = Some(display.clone());
            clip.indent_map = indent_map;
            clip.pending_sel = None;
            clip.hl_sync_pending = true;
        }
        self.sync_clip_highlights(cx);
        self.reveal_find_if_open(cx);
        // 新 TextView 挂载后立刻重绘，不再依赖高亮同步或下一次鼠标移动。
        cx.notify();
    }
}
