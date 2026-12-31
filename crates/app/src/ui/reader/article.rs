//! Reader pane article.

use super::*;

impl AppView {
    pub(super) fn render_article_body(
        &mut self,
        item: &Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        if self
            .clip_reader
            .as_ref()
            .is_some_and(|clip| clip.quarantine.is_some())
        {
            return div()
                .relative()
                .flex_1()
                .min_w(px(0.))
                .h_full()
                .w_full()
                .child(crate::ui::empty_state::empty_page_body(
                    crate::ui::empty_state::empty_page_glyph(IconName::Archive, true, &p),
                    crate::ui::empty_state::empty_page_text(
                        &p,
                        crate::i18n::t(fullfold_core::QUARANTINE_NOTICE_TITLE).to_string(),
                        crate::i18n::t(fullfold_core::QUARANTINE_NOTICE_BODY).to_string(),
                        p.text,
                    ),
                ));
        }
        // 目录刻度条贴阅读区左缘；目录卡展开时绝对定位悬浮，正文始终左右对称居中。
        let (pane_w, max_w, side_pad, compact, pane_x0) = self.reader_pane_geometry();
        let font_size = fullfold_core::config::typography::clamp_reader_font_size(
            self.settings.reader_font_size,
        ) as f32;
        let line_height = (fullfold_core::config::typography::clamp_reader_line_height(
            self.settings.reader_line_height,
        ) as f32)
            / 100.0;

        // 标题区与正文共用同一对内边距：正文列拉满面板（滚动条贴右缘），
        // 两者内容盒都靠这对内边距还原成原居中 max_w 列的几何。
        // 随文边注打开时把右侧留白换成边注区，正文列宽保持不变。
        let margin_visible = self.margin_notes_visible_for(pane_w);
        if let Some(clip) = &mut self.clip_reader {
            clip.margin_visible = margin_visible;
        }
        let (pad_l, pad_r) = super::annotations::layout::reader_column_pads_with_margin(
            pane_w,
            max_w,
            side_pad,
            // 由显式开关决定是否预留栏宽，删除最后一条时也不重排正文。
            self.clip_reader.as_ref().is_some_and(|clip| clip.annotations_open),
        );
        // 图片版位按内容列宽固化；列宽明显变化（改排版宽度、开关批注栏、缩放窗口）
        // 时防抖重建一次版位扩展，图片不越界且块高稳定。
        let content_w = (pane_w - pad_l - pad_r).max(0.0);
        self.maybe_reschedule_reader_width_rebuild(content_w, cx);
        let dir = self.clip_reader.as_ref().and_then(|c| c.dir.clone());
        let tv_state = self.clip_reader.as_ref().and_then(|c| c.tv_state.clone());
        // 译文重建后等新展示文本提交再恢复滚动锚（在 TextView 重新布局前生效，不闪回顶部）。
        self.consume_pending_translation_scroll(cx);

        // TextView 的滚轮滚动由 ScrollBounce 直接改滚动锚，不触发 ListState 的
        // scroll_handler；每帧读一次逻辑滚动位置，让目录高亮跟随正文。
        if let Some(tv) = &tv_state {
            let list = tv.read(cx).list_state();
            let scroll_top = list.logical_scroll_top();
            // 页尾可能无法把最后一个标题滚到视口顶部，此时目录应高亮最后一节。
            let at_end = list.is_scrolled_to_end() == Some(true);
            let top = scroll_top.item_ix;
            let offset_px = scroll_top.offset_in_item.as_f32().round() as i32;
            let mut changed = false;
            let mut scrolled = false;
            if let Some(clip) = &mut self.clip_reader {
                if margin_visible
                    && (clip.last_scroll_top != Some(top) || clip.last_scroll_px != offset_px)
                {
                    clip.scroll_followup_frame = true;
                    scrolled = true;
                }
                clip.last_scroll_top = Some(top);
                clip.last_scroll_px = offset_px;
                let next = clip
                    .toc
                    .iter()
                    .rposition(|entry| at_end || entry.block_ix <= top);
                if next != clip.toc_current {
                    clip.toc_current = next;
                    changed = true;
                }
            }
            if changed {
                #[cfg(feature = "devtools")]
                {
                    self.dev_dirty = true;
                }
                cx.notify();
            } else if scrolled {
                cx.notify();
            }
        }

        // 兜底同步一次选区（解决快拖/双击在 paint 之后才写出 selected_source_range 的帧差）
        if let Some(clip) = &mut self.clip_reader {
            if clip.sync_sel_frames > 0 {
                clip.sync_sel_frames -= 1;
                window.request_animation_frame();
            }
            // 滚动事件只登记标记；补帧请求在渲染上下文发起，避免事件回调空渲染栈 panic。
            // 这里已消费并清零，停止滚动后不会继续请求下一帧。
            if clip.take_scroll_followup_frame() {
                window.request_animation_frame();
            }
        }
        if let Some(tv) = &tv_state {
            let (is_sel, src_range, text) = {
                let s = tv.read(cx);
                (
                    s.is_selecting(),
                    s.selected_source_range(),
                    s.selected_text(),
                )
            };
            if !is_sel {
                if let Some(range) = src_range {
                    if range.start < range.end {
                        if let Some(clip) = &mut self.clip_reader {
                            // 选区源偏移是展示串坐标系（含缩进前缀），存高亮前映射回正文偏移；
                            // 再夹到字符边界，避免异常偏移进入后续切片。
                            let mapped = clip.indent_map.to_source(range.clone());
                            let source_range = clip
                                .markdown
                                .as_deref()
                                .map(|md| clamp_byte_range(md, mapped.clone()))
                                .unwrap_or(mapped);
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
                            // 展示层缩进不进入高亮 quote（导出与复制保持干净原文）。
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
                        }
                    }
                }
            }
        }

        let source_url_for_links = item.source_url.clone();

        let mut col = v_flex()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .items_center()
            .overflow_hidden();

        // 三类网页模板接管纯净阅读主体（抬头/失败图提示/Quiet 条保持原样；快照切换走 pane 原路径）。
        if let Some(template) = item.template.as_ref() {
            let image_overrides = self
                .clip_reader
                .as_ref()
                .map(|c| c.image_overrides.clone())
                .unwrap_or_default();
            let resolver =
                crate::reader_images::ReaderImageResolver::new(dir.clone(), image_overrides);
            let head = self.render_article_head(item, cx.weak_entity());
            let body = self.render_template_body(
                item,
                template,
                &resolver,
                pad_l,
                pad_r,
                font_size,
                line_height,
                head,
                cx,
            );
            col = col.child(body);
            return col;
        }

        // 正文舞台：目录刻度条覆盖在阅读区左缘，不随正文滚动；
        // 附带透明 canvas 探针贴齐 `reader_view` 扣除 `pb(28px)` 后的实际正文裁切区，
        // 每帧在 `paint` 阶段（晚于全树 `prepaint`，含虚拟列表内 `video_probe`）核对视口变化与
        // 滚出裁决，确保停帧或缩窗时立即补 1 帧卸载原生 WebView。
        let scroll_sink = self.video.scroll_rect_probe.clone();
        let video_sink = self.video.video_rect_probe.clone();
        let has_active_video = self.video.active_video.is_some();
        let synced_video = self.video.video_synced_probe;
        let video_offscreen = self.video.active_video_offscreen;
        let paint_gen = self.video.paint_gen;
        let scale = window.scale_factor();
        let scroll_probe = canvas(
            move |bounds, _window, _cx| {
                let prev = scroll_sink.get();
                let next = crate::snapshot_webview::ScrollViewportProbe {
                    origin: (bounds.origin.x.as_f32(), bounds.origin.y.as_f32()),
                    size: (bounds.size.width.as_f32(), bounds.size.height.as_f32()),
                    scale,
                    paint_gen,
                };
                scroll_sink.set(next);
                (prev, next)
            },
            move |_, (prev, next), window, _cx| {
                if has_active_video
                    && crate::snapshot_webview::inline_video_needs_followup_frame(
                        prev,
                        next,
                        video_sink.get(),
                        synced_video,
                        video_offscreen,
                        paint_gen,
                    )
                {
                    window.request_animation_frame();
                }
            },
        )
        .absolute()
        .inset_0()
        .size_full();
        let hit_tv = self.clip_reader.as_ref().and_then(|c| c.tv_state.clone());
        let views = self.clip_reader.as_ref()
            .filter(|_| self.settings.reader_show_annotations)
            .map(super::annotations::annotation_views)
            .unwrap_or_default();
        let hit_ranges = super::annotations::anchored_ranges(&views);
        let underline_items = self.clip_reader.as_ref().map(|clip| {
            super::annotations::overlay::underline_items(
                &views, p.is_dark, clip.active_hl_id.as_deref(), clip.hovered_hl_id.as_deref(),
            )
        }).unwrap_or_default();
        let mut body = v_flex()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .items_center()
            .overflow_hidden();
        // 目录按工具栏下方真实可见阅读区测量定位，不用示意图像素硬猜。
        if let Some(slot) = self.clip_reader.as_ref().map(|clip| clip.toc_body_h.clone()) {
            body = body.child(super::toc::toc_height_probe(slot, cx.weak_entity()));
        }

        // 状态化虚拟滚动 Markdown 正文（高亮条已移至窗口根层 absolute 悬浮，彻底零抖动）
        if let Some(state) = tv_state {
            // 图片版位扩展与 TextView 的 image_source 共用同一份来源解析：
            // 预处理映射优先（动图首帧、超大静态图副本、远程图占位图都走这里；
            // 远程地址必须命中，否则会落到 GPUI 的 NullHttpClient 变成空白）。
            let (image_overrides, tv_extensions) = self
                .clip_reader
                .as_ref()
                .map(|c| (c.image_overrides.clone(), c.tv_extensions.clone()))
                .unwrap_or_default();
            let image_resolver =
                crate::reader_images::ReaderImageResolver::new(dir.clone(), image_overrides);
            let base_url = source_url_for_links.clone();
            // 正文排版系统：标题层级、段落节奏、引用/代码/表格/列表/行内代码全部走
            // 共享 `reader_typography` 参数表与 palette/metrics token；明暗两套随主题生效。
            let tv_style = super::reader_typography::reader_text_view_style(&p, font_size);
            let chip_style = super::reader_typography::inline_code_style(&p);
            let blockquote_style = super::reader_typography::blockquote_style(&p);
            let list_style = super::reader_typography::list_marker_style(&p);
            let font_family = resolve_reader_font(&self.settings.reader_font, available_fonts(cx));
            // 滚动条（TextView 内建）画在 TextView 自身右缘：列拉满面板让滚动条贴住
            // 阅读面板右缘；左右内边距保持正文排版宽度与居中列一致（内边距进 padding box，
            // 不影响 inset_0 覆盖的滚动条槽位）。内边距与标题区共用同一计算。
            let reader_view = div()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .pb(px(28.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener({
                        let hit_tv = hit_tv.clone();
                        let hit_ranges = hit_ranges.clone();
                        move |this, ev: &MouseDownEvent, _window, cx| {
                            // 只响应正文列内的按下：左右留白点按不写拖选锚点、不清旧悬浮条。
                            let lx = ev.position.x.as_f32() - pane_x0;
                            if lx < pad_l || lx > pane_w - pad_r {
                                return;
                            }
                            // 原生 hit-test：点在已有标注上时保留激活态，松手无拖动即打开浮条。
                            let hit = hit_tv.as_ref().and_then(|tv| {
                                super::annotations::hit_at_point(tv, &hit_ranges, ev.position, cx)
                            });
                            if let Some(c) = &mut this.clip_reader {
                                c.sel_anchor_pos = Some(ev.position);
                                c.peek_hl_id = None;
                                c.cancel_annotation_hover_wait();
                                if hit.is_none() {
                                    c.pending_sel = None;
                                    c.active_hl_pill_open = false;
                                    if c.active_hl_id.take().is_some() {
                                        this.sync_clip_highlights(cx);
                                    }
                                    cx.notify();
                                }
                            }
                        }
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener({
                        let hit_tv = hit_tv.clone();
                        let hit_ranges = hit_ranges.clone();
                        move |this, ev: &MouseUpEvent, _window, cx| {
                            let anchor = this
                                .clip_reader
                                .as_ref()
                                .and_then(|c| c.sel_anchor_pos)
                                .unwrap_or(ev.position);
                            let dragged = {
                                let dx = anchor.x.as_f32() - ev.position.x.as_f32();
                                let dy = anchor.y.as_f32() - ev.position.y.as_f32();
                                (dx * dx + dy * dy).sqrt() > 4.0
                            };
                            if !dragged {
                                let hit = hit_tv.as_ref().and_then(|tv| {
                                    super::annotations::hit_at_point(
                                        tv,
                                        &hit_ranges,
                                        ev.position,
                                        cx,
                                    )
                                });
                                if let Some(id) = hit {
                                    this.activate_annotation(&id, cx);
                                    if let Some(tv) =
                                        this.clip_reader.as_ref().and_then(|c| c.tv_state.clone())
                                    {
                                        tv.update(cx, |state, cx| state.clear_selection(cx));
                                    }
                                    return;
                                }
                            }
                            let mut clear_emphasis = false;
                            if let Some(c) = &mut this.clip_reader {
                                if dragged {
                                    // 新划词优先：清掉旧激活标注，避免旧浮条与新选区叠两层。
                                    clear_emphasis = c.active_hl_id.take().is_some();
                                    c.active_hl_pill_open = false;
                                }
                                c.sync_sel_frames = c.sync_sel_frames.max(2);
                                cx.notify();
                            }
                            if clear_emphasis {
                                this.sync_clip_highlights(cx);
                            }
                        }
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    if this.settings.reader_show_annotations {
                        this.handle_annotation_hover(ev.position, cx);
                    }
                }))
                .on_scroll(cx.listener(|this, _: &ScrollEvent, _window, cx| {
                    // 正文滚动时收起临时浮条/预览，并登记一次「滚动后补 1 帧」；
                    // 横线与边注卡的补帧由 render_article_body 安全发起，绝不在事件回调里
                    // 调用 window.request_animation_frame()（rendered_entity_stack 为空会 panic）。
                    // 绝不常驻轮询：没有滚动就不登记，停滚后的下一帧消费即清零。
                    if let Some(c) = &mut this.clip_reader {
                        if c.pending_sel.is_some() {
                            if let Some(tv) = &c.tv_state {
                                tv.update(cx, |state, cx| state.clear_selection(cx));
                            }
                        }
                        c.note_article_scroll();
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .relative()
                        .size_full()
                        .child(scroll_probe)
                        .child({
                            let tv = TextView::new(&state)
                                .scrollable(true)
                                .selectable(true)
                                .style(tv_style)
                                .blockquote_style(blockquote_style)
                                .inline_code_style(chip_style)
                                .list_style(list_style)
                                .code_block_actions(crate::ui::reader_blocks::code_block_actions())
                                .markdown_extensions(
                                    tv_extensions.unwrap_or_else(crate::math::extensions),
                                )
                                .size_full()
                                .pl(px(pad_l))
                                .pr(px(pad_r))
                                .text_size(px(font_size))
                                .line_height(relative(line_height))
                                .image_source(move |uri: &SharedUri| {
                                    image_resolver.source(uri.as_ref())
                                })
                                .on_link_click(move |url: &SharedString, _, _, cx| {
                                    if let Some(target) =
                                        resolve_link_url(url.as_ref(), base_url.as_deref())
                                    {
                                        #[cfg(feature = "devtools")]
                                        if crate::devtools::intercept_open_url(&target) {
                                            return;
                                        }
                                        cx.open_url(&target);
                                    }
                                });
                            // 字体预设：选中的字族当前平台缺失时 resolve 返回 None，静默沿用默认字体。
                            if let Some(family) = font_family {
                                tv.font_family(family)
                            } else {
                                tv
                            }
                        })
                        // 横线/波浪线叠在文字之上；几何在画布 prepaint 现取最新排版，零重排。
                        .child({
                            let line_tv = state.clone();
                            let line_md = self
                                .clip_reader
                                .as_ref()
                                .and_then(|c| c.display_markdown.clone())
                                .unwrap_or_default();
                            super::annotations::overlay::underline_layer(
                                line_tv,
                                line_md,
                                underline_items,
                            )
                        }),
                );
            body = body.child(reader_view);
        }

        if let Some(toc) = self.render_toc(compact, cx) {
            body = body.child(self.compose_overlay(toc));
        }
        col = col.child(body);

        col
    }
}
