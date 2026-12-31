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
        let pane_w = self.reader_pane_base_width();
        let compact = pane_w < COMPACT_PANE_W;
        // 窄窗只留出刻度条所需的对称侧距（刻度条贴在左缘 28px 内），
        // 目录卡展开时悬浮覆盖，不再长期挤占正文宽度。
        let side_pad = reader_side_pad(pane_w);
        // 阅读面板在窗口中的左缘（分栏分隔条净宽 0，与渲染同源）：留白点按守卫用。
        (pane_w, max_w, side_pad, compact, sidebar + feed)
    }

    /// 阅读器顶栏 + 右侧标注面板的统一布局计划（生产渲染唯一入口）：
    /// 从真实 `ClipReaderState` 构造输入并调用纯函数 `plan_reader_chrome`。
    pub(super) fn reader_chrome_plan<'a>(
        &self,
        header: header_layout::ReaderHeaderInput<'a>,
    ) -> header_layout::ReaderChromePlan<'a> {
        let input = header_layout::ReaderChromeInput::from_reader_state(
            header,
            self.clip_reader.as_ref(),
            self.settings.reader_show_annotations,
            self.reader_max_w(),
            self.viewport_h,
        );
        header_layout::plan_reader_chrome(&input)
    }

    /// 设置里的阅读版宽档位。
    pub(super) fn reader_max_w(&self) -> f32 {
        match self.settings.reader_width.as_str() {
            "narrow" => 620.0,
            "wide" => 880.0,
            _ => 740.0,
        }
    }

    /// 阅读面板宽度。与真实布局同源：信息栏宽度按弹簧当前值取
    /// （inspector.rs 以 spring.value 设宽），收起动画期间弹簧尚未归零，
    /// 若按 collapsed() 立即取 0 会把面板估宽，正文短暂变窄。
    pub(crate) fn reader_pane_base_width(&self) -> f32 {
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

    /// 每帧渲染前归一标注状态：非文章或关闭显示时收起。
    /// 打开后宽屏走随文边注，窄窗纯净阅读走右侧抽屉。返回是否打开。
    pub(super) fn sync_annotation_layout(&mut self, _snapshot_mode: bool) -> bool {
        let Some((is_article, mut ann_open)) =
            self.clip_reader.as_ref().map(|clip| {
                let is_article = clip
                    .item
                    .as_ref()
                    .map(|i| i.kind == ItemKind::Article)
                    .unwrap_or(true);
                (is_article, clip.annotations_open)
            })
        else {
            return false;
        };
        if !is_article {
            ann_open = false;
        }
        if !self.settings.reader_show_annotations {
            ann_open = false;
        }
        if let Some(clip) = &mut self.clip_reader {
            if !ann_open {
                clip.anno_palette_id = None;
                clip.anno_drawer_anim.jump(0.0);
            }
            clip.annotations_open = ann_open;
        }
        ann_open
    }

    /// 正文实际可用的文字宽度（面板宽减去左右内边距）。
    pub(super) fn reader_content_width(&self) -> f32 {
        let (pane_w, max_w, side_pad, _, _) = self.reader_pane_geometry();
        let (pad_l, pad_r) = super::reader_column_pads(pane_w, max_w, side_pad);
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
        // 轮播图集槽位与图集标记同源；仅在 X / 小红书多图时携带非空槽位。
        let social_slots = clip
            .item
            .as_ref()
            .zip(clip.markdown.as_deref())
            .filter(|(item, md)| social::detect_social_kind_in(item, md).is_some())
            .map(|(item, md)| social::collect_social_media_slots(item, md))
            .filter(|slots| slots.len() >= 2)
            .unwrap_or_default();
        // 轮播图集与居中图片/行内固定版位始终注册，保证扩展配置在
        // 宽度重建前后保持一致；纯居中也吃列宽用于无尺寸兜底。
        let extensions = base
            .plugin(head_block::ReaderHeadPlugin::new(weak.clone()))
            .plugin(super::social_deck::SocialDeckPlugin::new(
                weak.clone(),
                content_w,
                social_slots,
            ))
            .plugin(x_post::QuotePlugin::new(clip, weak.clone()))
            .plugin(source_info::MetaLinePlugin::new(weak.clone()))
            .plugin(source_info::KeywordsLinePlugin::new(weak.clone()))
            .plugin(source_info::CitationBlockPlugin::new(weak.clone()))
            .plugin(reader_style::TagLinePlugin::new(weak.clone()))
            .plugin(reader_style::ReaderLinkCardPlugin::new(
                resolver.clone(),
                base_url.clone(),
                sizes.clone(),
                weak.clone(),
            ))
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
                sizes.clone(),
                content_w,
                resolver.clone(),
                Some(on_click),
            ))
            .plugin(crate::ui::reader_inline_html::InlineHtmlPlugin);
        let body_px = fullfold_core::config::typography::clamp_reader_font_size(
            self.settings.reader_font_size,
        ) as f32;
        let line_height = (fullfold_core::config::typography::clamp_reader_line_height(
            self.settings.reader_line_height,
        ) as f32)
            / 100.0;
        let translation_style = super::translation_blocks::TranslationTextStyle::from_setting(
            &self.settings.translation.text_style,
        );
        let base_url = clip.item.as_ref().and_then(|item| item.source_url.clone());
        let translation_plugin = super::translation_blocks::ReaderTranslationPlugin::new(
            weak.clone(),
            body_px,
            line_height,
            translation_style,
            base_url,
            resolver.clone(),
            sizes,
        );
        let extensions = extensions.plugin(translation_plugin);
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
    /// 首次加载与切换「首行缩进」共用，保证旧单槽前置 `<video data-ff-id="v0">`、
    /// X / 小红书图集前置块与目录 `block_ix` 永不丢失或错位。
    pub(crate) fn build_reader_display(
        item: Option<&Item>,
        md: &str,
        reader_indent: bool,
    ) -> (String, IndentMap, Vec<TocEntry>) {
        let (display, map, toc, _spans) = Self::build_reader_display_with_spans(item, md, reader_indent);
        (display, map, toc)
    }

    /// 与 [`Self::build_reader_display`] 同源，额外返回顶层块区间（单次 mdast 解析同时产出目录与滚动锚数据）。
    pub(crate) fn build_reader_display_with_spans(
        item: Option<&Item>,
        md: &str,
        reader_indent: bool,
    ) -> (String, IndentMap, Vec<TocEntry>, Vec<std::ops::Range<usize>>) {
        let video_prefix = item
            .map(|it| crate::ui::reader_video::legacy_video_prefix(it, md))
            .unwrap_or_default();
        let deck_marker = item
            .map(|it| social::social_deck_marker(it, md))
            .unwrap_or("");
        // 纯净阅读正文头（标题/元信息/提示条）与社交图集同为首部块：
        // 头部标记固定在最前，保证它随正文一起滚出视口；模板正文不走 TextView，
        // 由模板滚动容器自行包含头部，不插占位块。
        let include_head = item.is_some_and(head_block::include_reader_head);
        let leading = head_block::leading_block_for_item(include_head, deck_marker);
        let chat_plan = item.and_then(|it| {
            it.chat.as_ref().map(|archive| crate::ui::reader_chat::display_plan(md, archive))
                .or_else(|| x_post::display_plan(it, md))
        });
        let (display, indent_map) = IndentMap::build_display_with_chat_translation(
            md,
            reader_indent,
            &video_prefix,
            &leading,
            None,
            chat_plan.as_ref(),
        );
        let (toc, spans) = extract_toc_with_spans(&display);
        (display, indent_map, toc, spans)
    }

    /// 与 `build_reader_display` 同源，额外叠加译文块（双语/仅译文）。
    pub(crate) fn build_reader_display_translated(
        item: Option<&Item>,
        md: &str,
        reader_indent: bool,
        translation: &super::translation_blocks::TranslationDisplayInput<'_>,
    ) -> (String, IndentMap, Vec<TocEntry>) {
        let (display, map, toc, _spans) =
            Self::build_reader_display_translated_with_spans(item, md, reader_indent, translation);
        (display, map, toc)
    }

    /// 与 [`Self::build_reader_display_translated`] 同源，额外返回顶层块区间。
    pub(crate) fn build_reader_display_translated_with_spans(
        item: Option<&Item>,
        md: &str,
        reader_indent: bool,
        translation: &super::translation_blocks::TranslationDisplayInput<'_>,
    ) -> (String, IndentMap, Vec<TocEntry>, Vec<std::ops::Range<usize>>) {
        let video_prefix = item
            .map(|it| crate::ui::reader_video::legacy_video_prefix(it, md))
            .unwrap_or_default();
        let deck_marker = item
            .map(|it| social::social_deck_marker(it, md))
            .unwrap_or("");
        let include_head = item.is_some_and(head_block::include_reader_head);
        let leading = head_block::leading_block_for_item(include_head, deck_marker);
        let chat_plan = item.and_then(|it| {
            it.chat.as_ref().map(|archive| crate::ui::reader_chat::display_plan(md, archive))
                .or_else(|| x_post::display_plan(it, md))
        });
        let (display, indent_map) = IndentMap::build_display_with_chat_translation(
            md,
            reader_indent,
            &video_prefix,
            &leading,
            Some(translation),
            chat_plan.as_ref(),
        );
        let (toc, spans) = extract_toc_with_spans(&display);
        (display, indent_map, toc, spans)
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
        let current_clip_id = self.clip_reader.as_ref().map(|c| c.id.clone());
        let tr = &self.translation.reader;
        let tr_matches = tr.clip_id.is_some() && tr.clip_id == current_clip_id;
        let tr_display = tr_matches
            && tr.mode != fullfold_core::translate::TranslationMode::Original
            && (!tr.translations.is_empty() || !tr.failed.is_empty());
        let cache_key = if !tr_display {
            Some(ReaderDisplayKey::for_item(
                item_ref,
                &md,
                self.settings.reader_indent,
            ))
        } else {
            None
        };
        let cached = cache_key
            .as_ref()
            .and_then(|key| self.reader_display_cache.get(key));
        let prepared = if let Some(prepared) = cached {
            prepared
        } else {
            let (display, indent_map, toc) = if tr_display {
                let input = super::translation_blocks::TranslationDisplayInput {
                    blocks: &tr.blocks,
                    translations: &tr.translations,
                    failed: &tr.failed,
                    mode: tr.mode,
                };
                Self::build_reader_display_translated(
                    item_ref,
                    &md,
                    self.settings.reader_indent,
                    &input,
                )
            } else {
                Self::build_reader_display(item_ref, &md, self.settings.reader_indent)
            };
            let prepared = PreparedReaderDisplay {
                display,
                indent_map,
                toc,
            };
            if let Some(key) = cache_key {
                self.reader_display_cache
                    .insert(key, prepared.clone());
            }
            prepared
        };
        let PreparedReaderDisplay {
            display,
            indent_map,
            toc,
        } = prepared;
        let tv = cx.new(|cx| {
            TextViewState::markdown(&display, cx).hit_testable(true)
        });
        if let Some(clip) = &mut self.clip_reader {
            clip.toc = toc;
            clip.toc_current = None;
            clip.toc_scroll_anchor = None;
        }
        {
            let weak = cx.weak_entity();
            tv.read(cx).list_state().set_scroll_handler(
                move |event: &gpui_kit::ListScrollEvent, _window, cx: &mut gpui_kit::App| {
                    let _ = weak.update(cx, |this: &mut AppView, cx| {
                        let has_active_video = this.video.active_video.is_some();
                        this.translation_note_visible_items(event.visible_range.clone());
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
                // 批注命中定位：正文解析就绪后定位到对应高亮并强调批注卡。
                this.reveal_pending_highlight(cx);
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
