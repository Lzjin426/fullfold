//! Reader pane highlights.

use super::*;

impl AppView {
    pub fn sync_clip_highlights(&mut self, cx: &mut Context<Self>) {
        let is_dark = self.palette.is_dark;
        let Some(clip) = &self.clip_reader else {
            return;
        };
        let (Some(tv), Some(md), Some(item)) = (&clip.tv_state, &clip.markdown, &clip.item) else {
            return;
        };
        let highlights = if self.settings.reader_show_annotations {
            item.highlights.clone()
        } else {
            Vec::new()
        };
        let md = md.clone();
        let tv = tv.clone();
        let indent_map = clip.indent_map.clone();
        let active = clip.active_hl_id.clone();
        let hovered = clip.hovered_hl_id.clone();
        let display_markdown = clip.display_markdown.clone();
        // 页内查找只是视图层叠加：命中区间在这里并入同一次 set_range_highlights，
        // 用户划词高亮数据一字不动，关闭查找条即恢复原样。
        // 快照模式由页面 DOM 自己查找并回报计数，绝不能被隐藏正文的本地命中覆盖。
        let find = (clip.view_mode == ReaderViewMode::Clean && clip.find.open)
            .then(|| (clip.find.run.query.clone(), clip.find.run.active));
        let matches = tv.update(cx, |state, cx| {
            let rendered = state.rendered_text();
            let rendered_text = rendered.as_str();
            let rendered_len = rendered_text.len();
            let valid = |range: &std::ops::Range<usize>| {
                range.start < range.end
                    && range.end <= rendered_len
                    && rendered_text.is_char_boundary(range.start)
                    && rendered_text.is_char_boundary(range.end)
            };
            let mut regular = Vec::new();
            let mut emphasized = Vec::new();
            let mut invalid = 0usize;
            for hl in &highlights {
                // 高亮偏移存在正文坐标系里；TextView 的源偏移是展示串坐标系，先互换。
                let mapped = resolve_highlight_source_range(&md, hl)
                    .map(|src_range| indent_map.to_display(src_range))
                    .and_then(|src_range| rendered.range_for_source(src_range))
                    .or_else(|| {
                        let q = hl.quote.trim();
                        if q.is_empty() {
                            return None;
                        }
                        fullfold_core::highlight::locate_quote(
                            rendered_text,
                            q,
                            &hl.prefix,
                            &hl.suffix,
                            hl.start,
                        )
                    });
                let Some(r_range) = mapped else {
                    continue;
                };
                if !valid(&r_range) {
                    invalid += 1;
                    continue;
                }
                let active = active.as_deref() == Some(hl.id.as_str());
                let hovered = hovered.as_deref() == Some(hl.id.as_str());
                let Some(background) = super::annotations::palette::mark_background(
                    hl.style, &hl.color, is_dark, active || hovered,
                ) else {
                    continue;
                };
                let item = RangeHighlight::new(r_range, background);
                if active || hovered {
                    emphasized.push(item);
                } else {
                    regular.push(item);
                }
            }
            if invalid > 0 {
                crate::logging::line(
                    "WARN",
                    &format!("reader highlights: {invalid} invalid rendered ranges filtered"),
                );
            }
            let mut ranges = regular;
            ranges.extend(emphasized);
            let mut matches = Vec::new();
            if let Some((query, active)) = &find {
                if !query.trim().is_empty() {
                    matches = find_all_matches(rendered_text, query);
                    let active = if matches.is_empty() {
                        0
                    } else {
                        (*active).min(matches.len() - 1)
                    };
                    // 次级命中先画、当前激活最后画：后画的盖住重叠的底色。
                    for (ix, range) in matches.iter().enumerate() {
                        if !valid(range) {
                            continue;
                        }
                        let color = if ix == active {
                            find_active_hsla(is_dark)
                        } else {
                            find_soft_hsla(is_dark)
                        };
                        ranges.push(RangeHighlight::new(range.clone(), color));
                    }
                }
            }
            if let Err(err) = state.set_range_highlights(ranges, cx) {
                crate::logging::line("WARN", &format!("reader highlights rejected: {err}"));
            }
            matches
        });
        let _ = display_markdown;
        if find.is_some() {
            if let Some(find_state) = self.clip_reader.as_mut().map(|clip| &mut clip.find) {
                find_state.run.set_matches(matches);
            }
        }
    }

    /// 撤销最近一次划词高亮 / 批注改动（Ctrl+Z / Cmd+Z），只动当前文章本地历史。
    pub fn undo_highlight_change(&mut self, cx: &mut Context<Self>) -> bool {
        self.apply_highlight_history(false, true, cx)
    }

    /// Toast 绑定步骤的撤销：与键盘共用同一份历史，不覆盖当前可点 Toast。
    pub(crate) fn undo_highlight_change_silent(&mut self, cx: &mut Context<Self>) -> bool {
        self.apply_highlight_history(false, false, cx)
    }

    /// 重做被撤销的划词高亮 / 批注改动（Ctrl+Shift+Z / Ctrl+Y / Cmd+Shift+Z）。
    pub fn redo_highlight_change(&mut self, cx: &mut Context<Self>) -> bool {
        self.apply_highlight_history(true, true, cx)
    }

    fn apply_highlight_history(
        &mut self,
        redo: bool,
        announce: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let (id, ops, has_more) = {
            let Some(clip) = &mut self.clip_reader else {
                return false;
            };
            let Some(item) = &mut clip.item else {
                return false;
            };
            let current = item.highlights.clone();
            let Some(target) = (if redo {
                clip.hl_history.redo(&current)
            } else {
                clip.hl_history.undo(&current)
            }) else {
                return false;
            };
            // 撤销 / 重做也只发按 ID 增量：不拿本地旧快照整组覆盖另一窗口刚写的批注。
            let ops = fullfold_core::highlight_ops_between(&current, &target);
            item.highlights = target;
            if let Some(active) = &clip.active_hl_id {
                if let Some(hl) = item.highlights.iter().find(|h| &h.id == active) {
                    clip.active_hl_color = hl.color.clone();
                    clip.active_hl_style = hl.style;
                } else {
                    clip.active_hl_id = None;
                    clip.active_hl_pill_open = false;
                }
            }
            (
                item.id.clone(),
                ops,
                clip.hl_history.can_undo(),
            )
        };
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlight_ops: ops,
                ..Default::default()
            },
        });
        if announce {
            if redo {
                self.show_notice(crate::i18n::t("已重做标注改动").into());
            } else if has_more {
                self.show_notice(crate::i18n::t("已撤销标注改动").into());
            } else {
                self.show_notice(crate::i18n::t("已撤销到初始标注").into());
            }
        }
        cx.notify();
        true
    }

    /// 只负责把正文/快照滚动到目标高亮位置，不改变激活态与抽屉开合。
    fn reveal_highlight_scroll(&mut self, hl_id: &str, cx: &mut Context<Self>) {
        let Some(clip) = &self.clip_reader else {
            return;
        };
        // 网页快照模式：原生子窗口盖在 GPUI 上，必须把滚动命令送进 WebView。
        if clip.view_mode == ReaderViewMode::Snapshot {
            self.snapshot_webview.reveal_annotation(hl_id);
            return;
        }
        let (Some(tv), Some(md), Some(item)) = (&clip.tv_state, &clip.markdown, &clip.item) else {
            return;
        };
        let Some(hl) = item.highlights.iter().find(|h| h.id == hl_id).cloned() else {
            return;
        };
        let src_range = resolve_highlight_source_range(md, &hl);
        let indent_map = clip.indent_map.clone();
        let tv = tv.clone();
        tv.update(cx, |state, cx| {
            let rendered = state.rendered_text();
            let mapped = src_range
                // 高亮偏移在正文坐标系；TextView 源偏移是展示串坐标系（含缩进前缀），先互换。
                .map(|r| indent_map.to_display(r))
                .and_then(|r| rendered.range_for_source(r))
                .or_else(|| {
                    let q = hl.quote.trim();
                    if q.is_empty() {
                        return None;
                    }
                    let pos = rendered.as_str().find(q)?;
                    Some(pos..pos + q.len())
                });
            if let Some(r_range) = mapped {
                let _ = state.reveal_range(r_range, cx);
            }
        });
        if let Some(clip) = &mut self.clip_reader {
            clip.scroll_followup_frame = true;
        }
    }

    pub fn reveal_highlight(&mut self, hl_id: &str, cx: &mut Context<Self>) {
        let snapshot_mode = self
            .clip_reader
            .as_ref()
            .is_some_and(|clip| clip.view_mode == ReaderViewMode::Snapshot);
        self.reveal_highlight_scroll(hl_id, cx);
        if snapshot_mode {
            self.focus_annotation_from_snapshot(hl_id, cx);
        } else {
            self.activate_annotation(hl_id, cx);
        }
    }

    /// 抽屉卡片的「定位」交互：先收起抽屉遮罩再滚动正文/快照到高亮，并保持该标注
    /// 激活强调；全程不调用会重新打开抽屉的 `activate_annotation`，保证正文可见。
    pub(crate) fn locate_annotation_from_card(
        &mut self,
        hl_id: &str,
        step_to_snapshot: bool,
        cx: &mut Context<Self>,
    ) {
        let from_drawer = self.annotation_drawer_visible();
        if from_drawer {
            self.set_reader_annotations_visible(false, cx);
        }
        if step_to_snapshot {
            self.set_reader_view_mode(ReaderViewMode::Snapshot, cx);
        }
        if from_drawer {
            self.reveal_highlight_scroll(hl_id, cx);
            self.focus_annotation_from_snapshot(hl_id, cx);
        } else {
            self.reveal_highlight(hl_id, cx);
        }
    }

    /// 消费待定位批注：正文已就绪时定位并激活对应高亮；条目里已无该高亮则静默清掉。
    pub(crate) fn reveal_pending_highlight(&mut self, cx: &mut Context<Self>) {
        let Some(hl_id) = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.pending_highlight.clone())
        else {
            return;
        };
        let exists = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.item.as_ref())
            .is_some_and(|item| item.highlights.iter().any(|hl| hl.id == hl_id));
        if let Some(clip) = &mut self.clip_reader {
            clip.pending_highlight = None;
        }
        if exists {
            self.reveal_highlight(&hl_id, cx);
        }
    }

    /// 搜索定位：把正文滚到查询词第一次出现的位置。正文尚未解析出文本时不消费，
    /// 留给解析就绪回调重试；返回 true 表示已消费（找到与否都算）。
    pub(crate) fn reveal_clip_find(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(clip) = &self.clip_reader else {
            return false;
        };
        let Some(query) = clip.pending_find.clone() else {
            return false;
        };
        let Some(tv) = clip.tv_state.clone() else {
            return false;
        };
        let mut ready = false;
        let mut revealed = false;
        tv.update(cx, |state, cx| {
            let rendered = state.rendered_text();
            let hay = rendered.as_str();
            if hay.is_empty() {
                return;
            }
            ready = true;
            if let Some(range) = find_text_range(hay, &query) {
                let _ = state.reveal_range(range, cx);
                revealed = true;
            }
        });
        if ready {
            if let Some(clip) = &mut self.clip_reader {
                clip.pending_find = None;
                if revealed {
                    clip.scroll_followup_frame = true;
                }
            }
        }
        ready
    }

    pub fn copy_all_highlights_md(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.clip_reader.as_ref().and_then(|c| c.item.as_ref()) else {
            return;
        };
        if item.highlights.is_empty() {
            self.show_notice(crate::i18n::t("当前文章还没有高亮标注").into());
            return;
        }
        let lib_root = self.current_library_root();
        let live = self.active_editing_note_snapshot(cx);
        let live_ref = live.as_ref().map(|(id, text)| (id.as_str(), text.as_str()));
        let copied = super::annotations::drafts::format_highlights_markdown(
            &item.title,
            item.source_url.as_deref(),
            &item.highlights,
            |hl| {
                self.annotation_drafts
                    .resolve_with_live(&lib_root, &item.id, hl, live_ref)
            },
        );
        cx.write_to_clipboard(ClipboardItem::new_string(copied.markdown));
        self.show_notice(super::annotations::drafts::copy_annotations_notice(
            copied.total,
            copied.draft_count,
        ));
        cx.notify();
    }

    /// 剪藏右栏复制：若用户在正文里有划词选区，只复制选区（含选区内未提交草稿）；否则复制整篇（Markdown + HTML）。
    pub fn clip_reader_copy(&mut self, cx: &mut Context<Self>) -> bool {
        let selected = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.tv_state.as_ref())
            .map(|tv| {
                let s = tv.read(cx);
                (s.selected_text(), s.selected_source_range())
            })
            .filter(|(text, _)| !text.is_empty());
        if let Some((text, disp_range)) = selected {
            // 首行缩进是渲染层效果：复制时把行首的成对全角空格还原掉。
            let text = if self
                .clip_reader
                .as_ref()
                .is_some_and(|c| c.indent_map.has_indent())
            {
                strip_render_indent(&text)
            } else {
                text
            };
            let src_range = disp_range.and_then(|r| {
                self.clip_reader
                    .as_ref()
                    .map(|c| c.indent_map.to_source(r))
            });
            let (out, draft_count) = match (
                src_range,
                self.clip_reader.as_ref().and_then(|c| c.item.as_ref()),
            ) {
                (Some(range), Some(item)) if !item.highlights.is_empty() => {
                    let lib_root = self.current_library_root();
                    let live = self.active_editing_note_snapshot(cx);
                    let live_ref = live.as_ref().map(|(id, t)| (id.as_str(), t.as_str()));
                    super::annotations::drafts::format_scoped_selection_copy(
                        &text,
                        range,
                        &item.highlights,
                        |hl| {
                            self.annotation_drafts
                                .resolve_with_live(&lib_root, &item.id, hl, live_ref)
                        },
                    )
                }
                _ => (text, 0),
            };
            cx.write_to_clipboard(ClipboardItem::new_string(out));
            if draft_count > 0 {
                self.show_notice(crate::i18n::tf(
                    "已复制选中文字，含 {m} 条草稿",
                    &[("m", draft_count.to_string())],
                ));
            } else {
                self.show_notice(crate::i18n::t("已复制选中文字").into());
            }
            cx.notify();
            return true;
        }
        let Some(clip) = &self.clip_reader else {
            return false;
        };
        if clip.quarantine.is_some() {
            self.show_notice(crate::i18n::t("旧剪藏正文已隔离，请重新剪藏后再试").into());
            cx.notify();
            return true;
        }
        let Some(item) = &clip.item else {
            return false;
        };
        if item.kind == ItemKind::Image {
            self.bg.send(Job::CopyItems(vec![item.id.clone()]));
            return true;
        }
        // 视频条目没有正文：复制来源链接，绝不报「正文还在加载」。
        if item.kind == ItemKind::Video {
            let source = item.source_url.clone();
            match source.as_deref().map(str::trim).filter(|url| !url.is_empty()) {
                Some(url) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(url.to_string()));
                    self.show_notice(crate::i18n::t("已复制视频链接").into());
                }
                None => self.show_notice(crate::i18n::t("这个视频条目没有来源链接").into()),
            }
            cx.notify();
            return true;
        }
        let Some(markdown) = clip.markdown.clone() else {
            self.show_notice(crate::i18n::t("正文还在加载，稍后再试").into());
            cx.notify();
            return true;
        };
        let title = item.title.clone();
        let source = clip_source_line(item);
        let dir = clip.dir.clone();
        let plain = match &dir {
            Some(dir) => crate::absolutize_markdown_images(&markdown, dir),
            None => markdown.clone(),
        };
        let img_src = {
            let dir = dir.clone();
            move |dest: &str| match &dir {
                Some(dir) if !dest.contains("://") => crate::clipboard::file_url(&dir.join(dest)),
                _ => dest.to_string(),
            }
        };
        let html = crate::clipboard::render_html(&title, &source, &markdown, img_src);
        let dual = crate::clipboard::write_text_and_html(&plain, &html);
        if !dual {
            cx.write_to_clipboard(ClipboardItem::new_string(plain));
            self.show_notice(crate::i18n::t("已复制到剪贴板（Markdown）").into());
        } else {
            self.show_notice(crate::i18n::t("已复制到剪贴板（Markdown + HTML）").into());
        }
        cx.notify();
        true
    }

    /// 正文导出数据：绝对化本地图片路径的 Markdown 与对应 HTML。
    pub(super) fn clip_export_data(&self) -> Option<(String, String)> {
        let clip = self.clip_reader.as_ref()?;
        let item = clip.item.as_ref()?;
        let markdown = clip.markdown.as_ref()?;
        let dir = clip.dir.clone();
        let title = item.title.clone();
        let source = clip_source_line(item);
        // 导出/复制 Markdown 时，开启「导出时附带双语」且当前文章译文与内容哈希匹配才附带译文；
        // 关闭或未翻译时保持原文逐字节不变。
        let export_md = {
            let tr = &self.translation.reader;
            let same_doc = tr.clip_id.as_deref() == Some(clip.id.as_str())
                && tr.content_hash == fullfold_core::translate::content_hash(markdown);
            if same_doc {
                crate::app::translation_helpers::export_markdown_maybe_bilingual(
                    markdown,
                    self.settings.translation.export_bilingual,
                    &tr.blocks,
                    &tr.translations,
                )
            } else {
                markdown.clone()
            }
        };
        let plain = match &dir {
            Some(dir) => crate::absolutize_markdown_images(&export_md, dir),
            None => export_md.clone(),
        };
        let img_src = {
            let dir = dir.clone();
            move |dest: &str| match &dir {
                Some(dir) if !dest.contains("://") => crate::clipboard::file_url(&dir.join(dest)),
                _ => dest.to_string(),
            }
        };
        let html = crate::clipboard::render_html(&title, &source, &export_md, img_src);
        Some((plain, html))
    }

    pub fn clip_reader_copy_markdown(&mut self, cx: &mut Context<Self>) -> bool {
        if self.clip_reader.as_ref().is_some_and(|c| c.quarantine.is_some()) {
            self.show_notice(crate::i18n::t("旧剪藏正文已隔离，请重新剪藏后再试").into());
            cx.notify();
            return false;
        }
        let Some((plain, _)) = self.clip_export_data() else {
            self.show_notice(crate::i18n::t("正文还在加载，稍后再试").into());
            cx.notify();
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(plain));
        self.show_notice(crate::i18n::t("已复制 Markdown").into());
        cx.notify();
        true
    }

    pub fn clip_reader_copy_html(&mut self, cx: &mut Context<Self>) -> bool {
        if self.clip_reader.as_ref().is_some_and(|c| c.quarantine.is_some()) {
            self.show_notice(crate::i18n::t("旧剪藏正文已隔离，请重新剪藏后再试").into());
            cx.notify();
            return false;
        }
        let Some((_, html)) = self.clip_export_data() else {
            self.show_notice(crate::i18n::t("正文还在加载，稍后再试").into());
            cx.notify();
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(html));
        self.show_notice(crate::i18n::t("已复制 HTML").into());
        cx.notify();
        true
    }

    /// 切换阅读字体预设：只存预设名，点击即生效并持久化。
    pub(crate) fn set_reader_font(&mut self, preset: &str, cx: &mut Context<Self>) {
        if !READER_FONT_PRESETS.iter().any(|(id, _)| *id == preset) {
            return;
        }
        if self.settings.reader_font == preset {
            return;
        }
        self.settings.reader_font = preset.to_string();
        self.presentation.settings_font_slide.set(
            crate::ui::settings_modal::reader_font_phase(preset),
            (cx.reduce_motion() || !crate::motion::ui_motion_enabled()),
            Instant::now(),
        );
        self.save_preferences();
        cx.notify();
    }

    /// 恢复阅读器排版全部默认值（字号/行高/版宽/字体/首行缩进）。
    pub(crate) fn reset_reader_typography(&mut self, cx: &mut Context<Self>) {
        use fullfold_core::config::typography::{
            READER_FONT_DEFAULT, READER_FONT_SIZE_DEFAULT, READER_LINE_HEIGHT_DEFAULT,
            READER_WIDTH_DEFAULT,
        };
        self.settings.reader_font_size = READER_FONT_SIZE_DEFAULT;
        self.settings.reader_line_height = READER_LINE_HEIGHT_DEFAULT;
        self.settings.reader_width = READER_WIDTH_DEFAULT.to_string();
        self.set_reader_font(READER_FONT_DEFAULT, cx);
        if self.settings.reader_indent {
            self.set_reader_indent(false, cx);
        }
        self.settings.reader_default_mode = "clean".to_string();
        if !self.settings.reader_show_annotations {
            self.settings.reader_show_annotations = true;
            self.sync_clip_highlights(cx);
        }
        if !self.settings.reader_show_captions {
            self.settings.reader_show_captions = true;
            if self.clip_reader.as_ref().is_some_and(|c| c.tv_state.is_some()) {
                self.rebuild_clip_text_view(cx);
            }
        }
        self.sync_settings_seg_slides();
        self.save_preferences();
        cx.notify();
    }

    /// 切换首行缩进：展示用 Markdown 换代整篇重排，正文原文与高亮偏移不变。
    pub(crate) fn set_reader_indent(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.settings.reader_indent == on {
            return;
        }
        self.settings.reader_indent = on;
        self.save_preferences();
        if let Some(clip) = &mut self.clip_reader {
            if let (Some(md), Some(tv)) = (clip.markdown.clone(), clip.tv_state.clone()) {
                let (display, indent_map, toc) =
                    Self::build_reader_display(clip.item.as_ref(), &md, on);
                clip.display_markdown = Some(display.clone());
                clip.indent_map = indent_map;
                clip.toc = toc;
                if let Some(cur) = clip.toc_current
                    && cur >= clip.toc.len()
                {
                    clip.toc_current = None;
                }
                clip.hl_sync_pending = true;
                // 复用同一 TextViewState：只换文本，列表实体与滚动锚不重建。
                tv.update(cx, |state, cx| state.set_text(&display, cx));
            }
        }
        self.sync_clip_highlights(cx);
        cx.notify();
    }

    /// 顶栏归档按钮 / 快捷键共用：归档或取消归档当前剪藏。
    pub fn toggle_clip_archive(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = self.clip_reader.as_ref().and_then(|c| c.item.clone()) else {
            return false;
        };
        if let Some(clip) = &mut self.clip_reader {
            clip.archive_confirm_open = false;
        }
        let archived = item.status == ItemStatus::Archived;
        let target = if archived {
            ItemStatus::Filed
        } else {
            ItemStatus::Archived
        };
        let msg = if archived { crate::i18n::t("已取消归档") } else { crate::i18n::t("已归档") };
        self.set_status_for(vec![item.id], target, msg.into(), cx);
        true
    }

    pub fn open_current_clip_source_url(&mut self) {
        let reader_active = self.reader_scope_open();
        let clip_url = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.item.as_ref())
            .and_then(|it| it.open_source_url());
        let selection_url = self
            .collection
            .sel_item
            .as_ref()
            .and_then(|(_, it, _)| it.open_source_url());
        let url = crate::app::keyboard_scope::source_url_for_open(
            reader_active,
            clip_url,
            selection_url,
        )
        .map(str::to_string);
        match url
            .as_deref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            Some(u) => self.bg.send(Job::OpenUrl(u.to_string())),
            None => self.show_notice(crate::i18n::t("该条目没有原网页链接").into()),
        }
    }
}
