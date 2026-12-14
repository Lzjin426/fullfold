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
        let font_size = fullfold_core::config::typography::clamp_reader_font_size(self.settings.reader_font_size) as f32;
        let line_height = (fullfold_core::config::typography::clamp_reader_line_height(self.settings.reader_line_height) as f32) / 100.0;

        // 标题区与正文共用同一对内边距：正文列拉满面板（滚动条贴右缘），
        // 两者内容盒都靠这对内边距还原成原居中 max_w 列的几何。
        let (pad_l, pad_r) = reader_column_pads(pane_w, max_w, side_pad);
        // 图片版位按内容列宽固化；列宽明显变化（改排版宽度、开关批注栏、缩放窗口）
        // 时防抖重建一次版位扩展，图片不越界且块高稳定。
        let content_w = (pane_w - pad_l - pad_r).max(0.0);
        self.maybe_reschedule_reader_width_rebuild(content_w, cx);
        let dir = self.clip_reader.as_ref().and_then(|c| c.dir.clone());
        let tv_state = self.clip_reader.as_ref().and_then(|c| c.tv_state.clone());

        // TextView 的滚轮滚动由 ScrollBounce 直接改滚动锚，不触发 ListState 的
        // scroll_handler；每帧读一次逻辑滚动位置，把目录高亮对齐到首个可见块。
        if let Some(tv) = &tv_state {
            let top = tv.read(cx).list_state().logical_scroll_top().item_ix;
            let mut changed = false;
            if let Some(clip) = &mut self.clip_reader {
                clip.last_scroll_top = Some(top);
                let next = clip.toc.iter().rposition(|entry| entry.block_ix <= top);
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
            }
        }

        // 兜底同步一次选区（解决快拖/双击在 paint 之后才写出 selected_source_range 的帧差）
        if let Some(clip) = &mut self.clip_reader {
            if clip.sync_sel_frames > 0 {
                clip.sync_sel_frames -= 1;
                window.request_animation_frame();
            }
        }
        if let Some(tv) = &tv_state {
            let (is_sel, src_range, text) = {
                let s = tv.read(cx);
                (s.is_selecting(), s.selected_source_range(), s.selected_text())
            };
            if !is_sel {
                if let Some(range) = src_range {
                    if range.start < range.end {
                        if let Some(clip) = &mut self.clip_reader {
                            // 选区源偏移是展示串坐标系（含缩进前缀），存高亮前映射回正文偏移。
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

        let mut source_line = clip_source_line(item);
        if item.duration_ms > 0 && self.clip_reader.as_ref().and_then(|reader| reader.video.as_ref()).is_some() {
            if !source_line.is_empty() { source_line.push_str(" · "); }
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
        let mut head_box = v_flex()
            .w_full()
            .pl(px(pad_l))
            .pr(px(pad_r))
            .pt(px(22.))
            .pb(px(12.))
            .gap(px(6.))
            .flex_shrink_0()
            .child(
                div()
                    .text_size(px((font_size + 7.0).min(26.0)))
                    .line_height(relative(1.35))
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.text)
                    .child(item.title.clone()),
            );

        if !source_line.is_empty() {
            let mut src_el = h_flex()
                .id("rp:source-line")
                .gap(px(6.))
                .items_center()
                .text_size(px(12.5))
                .text_color(p.text_tertiary)
                .child(source_line);
            if let Some(u) = source_url_for_click.clone() {
                src_el = src_el
                    .cursor_pointer()
                    .hover(|s| s.text_color(p.accent))
                    .child(icon_el(IconName::ExternalLink, 11., p.text_tertiary))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.bg.send(Job::OpenUrl(u.clone()));
                        cx.notify();
                    }));
            }
            head_box = head_box.child(src_el);
        }

        if failed_count > 0 && !item.failed_images_dismissed {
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
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(0xB45309))
                            .child(format!(
                                "提示：有 {failed_count} 张外链图片没能保存到本地（正文以占位图显示）"
                            )),
                    )
                    .child({
                        let mut link = div()
                            .id("rp:failed-open-source")
                            .flex_shrink_0()
                            .cursor_pointer()
                            .text_size(px(11.5))
                            .text_color(rgb(0x92400E))
                            .hover(|s| s.underline());
                        if let Some(u) = source_url_for_click.clone() {
                            link = link.child("打开原文").on_click(cx.listener(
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

        // Quiet 同步状态：失联与待推只用小提示条，不弹大模态。
        if let Some(doc) = item.quiet_doc.clone() {
            let lost = self.quiet_integration.quiet_lost.contains(&item.id);
            let pending = doc.pending.len();
            let amber: Hsla = rgb(0xB45309).into();
            if lost {
                let relink_id = item.id.clone();
                let unlink_id = item.id.clone();
                let relink_h = self.hover_value("rp:quiet-relink");
                let unlink_h = self.hover_value("rp:quiet-unlink");
                head_box = head_box.child(
                    h_flex()
                        .mt(px(4.))
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(px(8.))
                        .bg(alpha_mul(rgb(0xF59E0B).into(), 0.12))
                        .gap(px(4.))
                        .items_center()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(amber)
                                .child("Quiet 文档已失联（被删除或改名）"),
                        )
                        .child(
                            text_button(
                                &p,
                                "rp:quiet-relink",
                                TextButtonKind::Secondary,
                                relink_h,
                            )
                            .h(px(22.))
                            .px(px(8.))
                            .cursor_pointer()
                            .child("重新关联")
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("rp:quiet-relink", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_quiet_export_dialog(vec![relink_id.clone()], window, cx);
                                this.begin_quiet_relink(cx);
                                cx.notify();
                            })),
                        )
                        .child(
                            text_button(
                                &p,
                                "rp:quiet-unlink",
                                TextButtonKind::Secondary,
                                unlink_h,
                            )
                            .h(px(22.))
                            .px(px(8.))
                            .cursor_pointer()
                            .child("解除关联")
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("rp:quiet-unlink", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.bg.send(Job::QuietUnlink {
                                    id: unlink_id.clone(),
                                });
                                cx.notify();
                            })),
                        ),
                );
            } else {
                // 正常关联：常驻一条轻量同步状态条，随时可「立即同步」，
                // 不再让用户等下一次启动（也去掉「下次启动会自动存档」的无奈文案）。
                let sync_id = item.id.clone();
                let versions_id = item.id.clone();
                let sync_h = self.hover_value("rp:quiet-sync");
                let versions_h = self.hover_value("rp:quiet-versions");
                let since = if doc.last_synced_at > 0 {
                    format!(
                        "上次同步 {}",
                        crate::ui::quiet_versions_modal::fmt_stamp(doc.last_synced_at)
                    )
                } else {
                    "尚未存档版本".to_string()
                };
                let label = if pending > 0 {
                    format!("{pending} 条批注待同步 · {since}")
                } else {
                    format!("Quiet 已关联 · {since}")
                };
                let color = if pending > 0 { amber } else { p.text_tertiary };
                head_box = head_box.child(
                    h_flex()
                        .mt(px(4.))
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(px(8.))
                        .bg(if pending > 0 {
                            alpha_mul(rgb(0xF59E0B).into(), 0.12)
                        } else {
                            p.subtle
                        })
                        .gap(px(6.))
                        .items_center()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(color)
                                .child(label),
                        )
                        .child(
                            text_button(&p, "rp:quiet-sync", TextButtonKind::Secondary, sync_h)
                                .h(px(22.))
                                .px(px(8.))
                                .cursor_pointer()
                                .child("立即同步")
                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                    this.set_hover_target(
                                        "rp:quiet-sync",
                                        if *h { 1. } else { 0. },
                                    );
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.bg.send(Job::QuietSyncDoc {
                                        id: sync_id.clone(),
                                    });
                                    this.show_notice("正在与 Quiet 同步…".into());
                                    cx.notify();
                                })),
                        )
                        .child(
                            text_button(
                                &p,
                                "rp:quiet-versions",
                                TextButtonKind::Secondary,
                                versions_h,
                            )
                            .h(px(22.))
                            .px(px(8.))
                            .cursor_pointer()
                            .child("版本历史")
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target(
                                    "rp:quiet-versions",
                                    if *h { 1. } else { 0. },
                                );
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_quiet_versions(versions_id.clone(), cx);
                                cx.notify();
                            })),
                        ),
                );
            }
        }

        col = col.child(head_box);
        if self.clip_reader.as_ref().and_then(|reader| reader.video.as_ref()).is_some() {
            col = col.child(self.render_video_body(item, window, cx));
        }

        // 正文舞台：目录刻度条覆盖在阅读区左缘，不随正文滚动。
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
            let image_resolver = crate::reader_images::ReaderImageResolver::new(
                dir.clone(),
                image_overrides,
            );
            let base_url = source_url_for_links.clone();
            // 行内代码芯片：底色/圆角/内边距走应用 token（p.hover + RADIUS_CHIP），
            // 等宽字形由渲染器默认取主题 mono 族；明暗两套随主题自动生效。
            let tv_style = TextViewStyle::default().paragraph_gap(rems(0.95));
            let chip_style = inline_code_chip_style(&p);
            let font_family =
                resolve_reader_font(&self.settings.reader_font, available_fonts(cx));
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
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        // 只响应正文列内的按下：左右留白点按不写拖选锚点、不清旧悬浮条。
                        let lx = ev.position.x.as_f32() - pane_x0;
                        if lx < pad_l || lx > pane_w - pad_r {
                            return;
                        }
                        // 记录拖选起点并收起旧悬浮条
                        if let Some(c) = &mut this.clip_reader {
                            c.sel_anchor_pos = Some(ev.position);
                            if c.pending_sel.is_some() || c.sel_popover_pos.is_some() {
                                c.pending_sel = None;
                                c.sel_popover_pos = None;
                                cx.notify();
                            }
                        }
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseUpEvent, _window, cx| {
                        // 计算选区上方居中锚点，并安排 2 帧后置同步以读取 paint 后的选区范围
                        if let Some(c) = &mut this.clip_reader {
                            let anchor = c.sel_anchor_pos.unwrap_or(ev.position);
                            let mid_x = (anchor.x.as_f32() + ev.position.x.as_f32()) * 0.5;
                            let top_y = anchor.y.as_f32().min(ev.position.y.as_f32());
                            c.sel_popover_pos = Some(point(px(mid_x), px(top_y)));
                            c.sync_sel_frames = c.sync_sel_frames.max(2);
                        }
                        cx.notify();
                    }),
                )
                .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| {
                    // 正文滚动时自动收起悬浮标注条，避免与选区错位漂移
                    if let Some(c) = &mut this.clip_reader {
                        if c.pending_sel.is_some() {
                            c.pending_sel = None;
                            c.sel_popover_pos = None;
                            cx.notify();
                        }
                    }
                }))
                .child({
                    let tv = TextView::new(&state)
                        .scrollable(true)
                        .selectable(true)
                        .style(tv_style)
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
                        .image_source(move |uri: &SharedUri| image_resolver.source(uri.as_ref()))
                        .on_link_click(move |url: &SharedString, _, _, cx| {
                            if let Some(target) = resolve_link_url(url.as_ref(), base_url.as_deref())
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
                });
            body = body.child(reader_view);
        }

        if let Some(toc) = self.render_toc(compact, cx) {
            body = body.child(toc);
        }
        col = col.child(body);

        col
    }

    /// 阅读区左缘刻度条：悬停时原位展开为目录卡；刻度、卡片与高亮共用同一份正文解析结果。
    pub(super) fn render_toc(&mut self, compact: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        const ITEM_H: f32 = 30.0;
        const CARD_PAD: f32 = 6.0;

        let p = self.palette;
        let clip = self.clip_reader.as_ref()?;
        if clip.toc.is_empty() {
            return None;
        }
        let toc = clip.toc.clone();
        let current = clip.toc_current;
        let open = clip.toc_open();

        let card_w = if compact { 168.0 } else { 240.0 };
        let max_card_h = (self.viewport_h - 260.0).clamp(200.0, 460.0);
        let card_h = ((toc.len() as f32) * ITEM_H + CARD_PAD * 2.0).min(max_card_h);
        // 标题很多时间距同步收缩：整列高度绝不超过阅读区可用高度（不设硬下限，避免溢出）。
        let max_rail_h = (self.viewport_h - 300.0).clamp(140.0, 460.0);
        let (tick_slot, rail_h) = toc_tick_layout(toc.len(), max_rail_h);

        let idle = alpha_mul(p.text, 0.14);
        let active = p.text;

        let mut rail = v_flex().id("toc:rail").relative().w(px(28.)).h(px(rail_h));
        for (ix, entry) in toc.iter().enumerate() {
            let len = match entry.level {
                1 => 20.0,
                2 => 14.0,
                _ => 9.0,
            };
            let is_current = current == Some(ix);
            let tick = div()
                .id(format!("toc:tick:{ix}"))
                .h(px(tick_slot))
                .w_full()
                .flex()
                .items_center()
                .cursor_pointer()
                .child(
                    div()
                        .w(px(len))
                        .h(px(2.0))
                        .rounded(px(1.0))
                        .bg(if is_current { active } else { idle }),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(clip) = &mut this.clip_reader {
                        clip.toc_pinned = !clip.toc_pinned;
                        clip.toc_dismissed = false;
                    }
                    #[cfg(feature = "devtools")]
                    {
                        this.dev_dirty = true;
                    }
                    cx.notify();
                }));
            rail = rail.child(tick);
        }

        let mut list = v_flex()
            .id("toc:list")
            .w_full()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scrollbar();
        for (ix, entry) in toc.iter().enumerate() {
            let is_current = current == Some(ix);
            let indent = match entry.level {
                2 => 14.0,
                3 => 28.0,
                _ => 0.0,
            };
            let mut row = div()
                .id(format!("toc:item:{ix}"))
                .relative()
                // 行高随标题折行自适应：固定行高会把第二行文字压到下一条目上。
                .min_h(px(ITEM_H))
                .py(px(3.0))
                .w_full()
                .flex_shrink_0()
                .pl(px(8.0 + indent))
                .pr(px(8.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(px(12.5))
                .text_color(if is_current { p.accent } else { p.text_secondary })
                .when(is_current, |d| d.font_weight(FontWeight::MEDIUM))
                .when(!is_current, |d| d.hover(|s| s.bg(alpha_mul(p.hover, 0.8))))
                .child(
                    div()
                        .min_w(px(0.))
                        // 最多两行，超出在第二行末省略；不能只靠单行截断——
                        // 截断后的文本在换行布局里仍可能再折行，撑破固定行高。
                        .line_clamp(2)
                        .text_ellipsis()
                        .child(entry.title.clone()),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.toc_goto(ix, cx);
                }));
            #[cfg(feature = "devtools")]
            if ix == 0 {
                row = row.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.toc_first_item.clone(),
                ));
            }
            list = list.child(row);
        }

        let card = v_flex()
            .id("toc:card")
            .relative()
            .w_full()
            .h(px(card_h))
            .rounded(px(12.0))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .p(px(CARD_PAD))
            .child(list);
        #[cfg(feature = "devtools")]
        let card = card.child(crate::devtools::rect_probe(
            self.devtools_hub.rects.toc_panel.clone(),
        ));

        let (zone_w, zone_h) = if open {
            (card_w, card_h)
        } else {
            (28.0, rail_h)
        };
        let mut zone = div()
            .id("toc:zone")
            .w(px(zone_w))
            .h(px(zone_h))
            .flex_shrink_0()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if let Some(clip) = &mut this.clip_reader {
                    clip.toc_hovered = *hovered;
                    clip.toc_dismissed = false;
                }
                #[cfg(feature = "devtools")]
                {
                    this.dev_dirty = true;
                }
                cx.notify();
            }))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if let Some(clip) = &mut this.clip_reader {
                    if clip.toc_pinned || clip.toc_hovered {
                        clip.toc_pinned = false;
                        clip.toc_hovered = false;
                        clip.toc_dismissed = true;
                        #[cfg(feature = "devtools")]
                        {
                            this.dev_dirty = true;
                        }
                        cx.notify();
                    }
                }
            }));
        zone = if open {
            zone.child(card)
        } else {
            #[cfg(feature = "devtools")]
            let rail = rail.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.toc_rail.clone(),
            ));
            zone.child(rail)
        };

        Some(
            div()
                .absolute()
                .left(px(10.))
                .top(px(12.))
                .w(px(card_w))
                .flex()
                .flex_col()
                .items_start()
                .child(zone)
                .into_any_element(),
        )
    }

    /// 点击目录：把对应标题滚到视口顶部并乐观高亮，滚动回调随后校准。
    pub(super) fn toc_goto(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(clip) = &mut self.clip_reader else {
            return;
        };
        let Some(entry) = clip.toc.get(ix).cloned() else {
            return;
        };
        clip.toc_current = Some(ix);
        let tv = clip.tv_state.clone();
        if let Some(tv) = tv {
            // 直接按块下标把标题对齐到视口顶部：reveal_range 只保证「可见」，
            // 从下方点的标题会停在屏幕底部，不符合目录跳转的预期。
            let list = tv.read(cx).list_state().clone();
            list.scroll_to(gpui_kit::ListOffset {
                item_ix: entry.block_ix,
                offset_in_item: px(0.),
            });
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }
}
