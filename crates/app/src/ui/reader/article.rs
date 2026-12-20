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
            margin_visible,
        );
        // 图片版位按内容列宽固化；列宽明显变化（改排版宽度、开关批注栏、缩放窗口）
        // 时防抖重建一次版位扩展，图片不越界且块高稳定。
        let content_w = (pane_w - pad_l - pad_r).max(0.0);
        self.maybe_reschedule_reader_width_rebuild(content_w, cx);
        let dir = self.clip_reader.as_ref().and_then(|c| c.dir.clone());
        let tv_state = self.clip_reader.as_ref().and_then(|c| c.tv_state.clone());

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

        let md_for_head = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.markdown.as_deref())
            .unwrap_or("");
        let social_kind = social::detect_social_kind(item);
        let social_md = social_kind.map(|_| md_for_head.to_string());
        let hide_dup_title = match (social_kind, social_md.as_deref()) {
            (Some(kind), Some(md)) => social::should_hide_social_title(item, kind, md),
            _ => should_hide_duplicate_title(item, md_for_head),
        };
        let mut source_line = clip_source_line(item);
        if item.duration_ms > 0 && !item.effective_videos().is_empty() {
            if !source_line.is_empty() {
                source_line.push_str(" · ");
            }
            source_line.push_str(&duration_label(item.duration_ms));
        }
        let source_url_for_click = item.source_url.clone();
        let source_url_for_links = item.source_url.clone();
        let failed_count = item.failed_images.len();

        let mut col = v_flex()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .items_center()
            .overflow_hidden();

        // 标题与元信息区（不随滚动丢弃层级，紧凑置顶）；宽度与正文共用 pad_l/pad_r。
        // X 普通短推文去掉与首段重复的大号 H1，改为清爽的「作者 + 站点 + 时间 + 原文外链」抬头。
        let mut head_box = v_flex()
            .w_full()
            .pl(px(pad_l))
            .pr(px(pad_r))
            .pt(px(if hide_dup_title { 16. } else { 28. }))
            .pb(px(if hide_dup_title { 8. } else { 16. }))
            .gap(px(if hide_dup_title { 6. } else { 8. }))
            .flex_shrink_0();

        if let (Some(kind), Some(md)) = (social_kind, social_md.as_deref()) {
            let slots = social::collect_social_media_slots(item, md);
            head_box =
                head_box.child(self.render_social_header(item, kind, md, &slots, font_size, cx));
            if let Some(banner) = self.render_social_missing_banner(item, &slots, cx) {
                head_box = head_box.child(banner);
            }
        } else if hide_dup_title {
            let author = item
                .author
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let mut meta_parts: Vec<String> = Vec::new();
            if let Some(site) = clip_source_site(item.source_url.as_deref()) {
                meta_parts.push(site);
            }
            if let Some(date) = clip_source_date(item.published_at.as_deref()) {
                meta_parts.push(date);
            }
            let meta_text = meta_parts.join(" · ");
            let mut row = h_flex()
                .id("rp:tweet-head")
                .gap(px(8.))
                .items_center()
                .flex_wrap();
            if let Some(author_name) = author {
                row = row.child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(author_name),
                );
            }
            let tail_text = if !meta_text.is_empty() {
                meta_text
            } else {
                source_line.clone()
            };
            if !tail_text.is_empty() || source_url_for_click.is_some() {
                let mut src_el = h_flex()
                    .id("rp:source-line")
                    .gap(px(5.))
                    .items_center()
                    .text_size(px(12.5))
                    .text_color(p.text_tertiary);
                if !tail_text.is_empty() {
                    src_el = src_el.child(tail_text);
                }
                if let Some(u) = source_url_for_click.clone() {
                    src_el = src_el
                        .cursor_pointer()
                        .hover(|s| s.text_color(p.accent))
                        .child(icon_el(IconName::ExternalLink, 11.5, p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.bg.send(Job::OpenUrl(u.clone()));
                            cx.notify();
                        }));
                }
                row = row.child(src_el);
            }
            head_box = head_box.child(row);
        } else {
            head_box = head_box.child(
                div()
                    .text_size(px((font_size + 7.0).clamp(21.0, 26.0)))
                    .line_height(relative(1.38))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(item.title.clone()),
            );

            let author = item
                .author
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let date_text = format_published_date(item.published_at.as_deref());
            let time_text = if item.duration_ms > 0 && !item.effective_videos().is_empty() {
                format_duration_cn(item.duration_ms)
            } else if item.reading_min > 0 {
                Some(crate::i18n::tf(
                    "{} 分钟",
                    &[("0", format!("{}", item.reading_min))],
                ))
            } else {
                None
            };
            let dot_color = alpha_mul(p.border, 0.9);
            let mut byline_parts: Vec<AnyElement> = Vec::new();
            let push_dot = |parts: &mut Vec<AnyElement>| {
                parts.push(
                    div()
                        .w(px(3.))
                        .h(px(3.))
                        .rounded(px(1.5))
                        .bg(dot_color)
                        .into_any_element(),
                );
            };
            if let Some(author) = author {
                byline_parts.push(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_secondary)
                        .child(author.to_string())
                        .into_any_element(),
                );
            }
            if let Some(date) = date_text {
                if !byline_parts.is_empty() {
                    push_dot(&mut byline_parts);
                }
                byline_parts.push(div().child(date).into_any_element());
            }
            if let Some(time) = time_text {
                if !byline_parts.is_empty() {
                    push_dot(&mut byline_parts);
                }
                byline_parts.push(div().child(time).into_any_element());
            }
            if let Some(url) = source_url_for_click.clone() {
                if !byline_parts.is_empty() {
                    push_dot(&mut byline_parts);
                }
                byline_parts.push(
                    h_flex()
                        .id("rp:source-link")
                        .items_center()
                        .gap(px(3.))
                        .cursor_pointer()
                        .hover(|s| s.text_color(p.accent))
                        .child(icon_el(IconName::ExternalLink, 12., p.text_tertiary))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.bg.send(Job::OpenUrl(url.clone()));
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
            if !byline_parts.is_empty() {
                head_box = head_box.child(
                    h_flex()
                        .id("rp:byline")
                        .items_center()
                        .gap(px(10.))
                        .mt(px(10.))
                        .text_size(px(12.))
                        .line_height(relative(1.67))
                        .text_color(p.text_tertiary)
                        .children(byline_parts),
                );
            }
        }

        if social_kind.is_none() && failed_count > 0 && !item.failed_images_dismissed {
            let dismiss_id = item.id.clone();
            head_box = head_box.child(
                h_flex()
                    .mt(px(4.))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(8.))
                    .bg(alpha_mul(rgb(0xF59E0B).into(), 0.12))
                    .gap(px(6.))
                    .items_center()
                    .child(div().text_size(px(11.5)).text_color(rgb(0xB45309)).child(
                        crate::i18n::tf(
                            "提示：有 {failed_count} 张外链图片没能保存到本地（正文以占位图显示）",
                            &[("failed_count", format!("{}", failed_count))],
                        ),
                    ))
                    .child({
                        let mut link = div()
                            .id("rp:failed-open-source")
                            .flex_shrink_0()
                            .cursor_pointer()
                            .text_size(px(11.5))
                            .text_color(rgb(0x92400E))
                            .hover(|s| s.underline());
                        if let Some(u) = source_url_for_click.clone() {
                            link = link.child(crate::i18n::t("打开原文")).on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.bg.send(Job::OpenUrl(u.clone()));
                                    cx.notify();
                                },
                            ));
                        }
                        link
                    })
                    .child(
                        div()
                            .id("rp:failed-images-dismiss")
                            .ml(px(2.))
                            .w(px(18.))
                            .h(px(18.))
                            .rounded(px(9.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(alpha_mul(rgb(0xB45309).into(), 0.14)))
                            .child(icon_el(IconName::X, 10., rgb(0xB45309).into()))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                // 立即从当前界面收起提示条，并持久记住用户已关闭。
                                if let Some(clip) = &mut this.clip_reader {
                                    if let Some(current) = &mut clip.item {
                                        if current.id == dismiss_id {
                                            current.failed_images.clear();
                                            current.failed_images_dismissed = true;
                                        }
                                    }
                                }
                                this.bg.send(Job::Patch {
                                    id: dismiss_id.clone(),
                                    patch: Patch {
                                        clear_failed_images: true,
                                        ..Default::default()
                                    },
                                });
                                cx.notify();
                            })),
                    ),
            );
        }

        #[cfg(feature = "devtools")]
        {
            head_box = head_box.child(crate::devtools::content_width_probe(
                self.devtools_hub.rects.reader_article_col.clone(),
            ));
        }

        // 单帖多视频：存在 ≥2 条视频且尚有未下载视频时，在抬头下方提供极简「一键下载本帖全部视频」入口。
        let videos = item.effective_videos();
        if videos.len() >= 2 {
            let clip_video = self.clip_reader.as_ref().and_then(|c| c.video.as_ref());
            let pending_count = videos
                .iter()
                .filter(|v| {
                    crate::ui::reader_video::resolve_playable_video_file(
                        dir.as_deref(),
                        item,
                        v,
                        clip_video,
                    )
                    .is_none()
                })
                .count();
            if pending_count > 0 {
                head_box = head_box.child(
                    h_flex()
                        .mt(px(4.))
                        .items_center()
                        .justify_between()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .bg(p.subtle)
                        .border_1()
                        .border_color(p.divider)
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_secondary)
                                .child(crate::i18n::tf(
                                    "本帖包含 {total} 个视频（{pending} 个尚未存本地）",
                                    &[
                                        ("total", videos.len().to_string()),
                                        ("pending", pending_count.to_string()),
                                    ],
                                )),
                        )
                        .child(
                            div()
                                .id("rp:video-dl-all")
                                .h(px(24.))
                                .px(px(10.))
                                .rounded(px(6.))
                                .bg(p.text)
                                .hover(|s| s.opacity(0.88))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.canvas)
                                .child(crate::i18n::t("一键下载全部视频"))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.download_all_videos_in_current_clip(cx);
                                })),
                        ),
                );
            }
        }

        // Quiet 提示条：默认隐藏；双向同步关闭时恒不渲染，开启后也只在失联 / 推送失败 / 有新改动时浮出。
        if let Some(banner) = self.render_quiet_banner(item, cx) {
            head_box = head_box.child(banner);
        }

        col = col.child(head_box);

        // 三类网页模板接管纯净阅读主体（抬头/失败图提示/Quiet 条保持原样；快照切换走 pane 原路径）。
        if let Some(template) = item.template.as_ref() {
            let image_overrides = self
                .clip_reader
                .as_ref()
                .map(|c| c.image_overrides.clone())
                .unwrap_or_default();
            let resolver =
                crate::reader_images::ReaderImageResolver::new(dir.clone(), image_overrides);
            let body = self.render_template_body(
                item,
                template,
                &resolver,
                pad_l,
                pad_r,
                font_size,
                line_height,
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
        let hit_ranges = self
            .clip_reader
            .as_ref()
            .map(|clip| {
                let views = super::annotations::annotation_views(clip);
                super::annotations::anchored_ranges(&views)
            })
            .unwrap_or_default();
        let underline_items = match self.clip_reader.as_ref() {
            Some(clip) => {
                let views = super::annotations::annotation_views(clip);
                super::annotations::overlay::underline_items(
                    &views,
                    p.is_dark,
                    clip.active_hl_id.as_deref(),
                    clip.hovered_hl_id.as_deref(),
                )
            }
            None => Vec::new(),
        };
        let mut body = v_flex()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .items_center()
            .overflow_hidden();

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
            // 行内代码芯片：底色/圆角/内边距走应用 token（p.hover + RADIUS_CHIP），
            // 等宽字形由渲染器默认取主题 mono 族；明暗两套随主题自动生效。
            let tv_style = TextViewStyle::default()
                .paragraph_gap(rems(super::reader_style::READER_PARAGRAPH_GAP_REMS));
            let chip_style = inline_code_chip_style(&p);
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
                                if hit.is_none() {
                                    c.pending_sel = None;
                                    c.sel_popover_pos = None;
                                    c.active_hl_pill_open = false;
                                    c.active_hl_pill_anchor = None;
                                    c.peek_hl_id = None;
                                    c.hover_gen = c.hover_gen.wrapping_add(1);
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
                                    if let Some(c) = &mut this.clip_reader {
                                        c.pending_sel = None;
                                        c.sel_popover_pos = None;
                                    }
                                    this.activate_annotation(&id, Some(ev.position), cx);
                                    if let Some(tv) =
                                        this.clip_reader.as_ref().and_then(|c| c.tv_state.clone())
                                    {
                                        tv.update(cx, |state, cx| state.clear_selection(cx));
                                    }
                                    return;
                                }
                            }
                            let mut dirty = false;
                            if let Some(c) = &mut this.clip_reader {
                                if dragged {
                                    // 新划词优先：清掉旧激活标注，避免旧浮条与新选区叠两层。
                                    c.active_hl_id = None;
                                    c.active_hl_pill_open = false;
                                    c.active_hl_pill_anchor = None;
                                }
                                let mid_x = (anchor.x.as_f32() + ev.position.x.as_f32()) * 0.5;
                                let top_y = anchor.y.as_f32().min(ev.position.y.as_f32());
                                c.sel_popover_pos = Some(point(px(mid_x), px(top_y)));
                                c.sync_sel_frames = c.sync_sel_frames.max(2);
                                dirty = true;
                            }
                            if dirty {
                                cx.notify();
                            }
                        }
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    this.handle_annotation_hover(ev.position, cx);
                }))
                .on_scroll(cx.listener(|this, _: &ScrollEvent, _window, cx| {
                    // 正文滚动时收起临时浮条/预览，并登记一次「滚动后补 1 帧」；
                    // 横线与边注卡的补帧由 render_article_body 安全发起，绝不在事件回调里
                    // 调用 window.request_animation_frame()（rendered_entity_stack 为空会 panic）。
                    // 绝不常驻轮询：没有滚动就不登记，停滚后的下一帧消费即清零。
                    if let Some(c) = &mut this.clip_reader {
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
                                .blockquote_style(super::reader_style::reader_blockquote_style(&p))
                                .inline_code_style(chip_style)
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
            body = body.child(toc);
        }
        col = col.child(body);

        col
    }
}
