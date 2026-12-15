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
        let highlights = item.highlights.clone();
        let md = md.clone();
        let tv = tv.clone();
        let indent_map = clip.indent_map.clone();
        // 页内查找只是视图层叠加：命中区间在这里并入同一次 set_range_highlights，
        // 用户划词高亮数据一字不动，关闭查找条即恢复原样。
        let find = clip
            .find
            .open
            .then(|| (clip.find.run.query.clone(), clip.find.run.active));
        let matches = tv.update(cx, |state, cx| {
            let rendered = state.rendered_text();
            let mut ranges = Vec::new();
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
                        let pos = rendered.as_str().find(q)?;
                        Some(pos..pos + q.len())
                    });
                if let Some(r_range) = mapped {
                    ranges.push(RangeHighlight::new(r_range, highlight_hsla(&hl.color, is_dark)));
                }
            }
            let mut matches = Vec::new();
            if let Some((query, active)) = &find {
                if !query.trim().is_empty() {
                    matches = find_all_matches(rendered.as_str(), query);
                    let active = if matches.is_empty() {
                        0
                    } else {
                        (*active).min(matches.len() - 1)
                    };
                    // 次级命中先画、当前激活最后画：后画的盖住重叠的底色。
                    for (ix, range) in matches.iter().enumerate() {
                        let color = if ix == active {
                            find_active_hsla(is_dark)
                        } else {
                            find_soft_hsla(is_dark)
                        };
                        ranges.push(RangeHighlight::new(range.clone(), color));
                    }
                }
            }
            let _ = state.set_range_highlights(ranges, cx);
            matches
        });
        if find.is_some() {
            if let Some(find_state) = self.clip_reader.as_mut().map(|clip| &mut clip.find) {
                find_state.run.set_matches(matches);
            }
        }
    }

    pub fn create_highlight_from_pending(
        &mut self,
        sel: PendingSelection,
        color: &str,
        open_note: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (id, hl, mut next_list, tv_opt) = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            clip.pending_sel = None;
            clip.sel_popover_pos = None;
            clip.active_hl_color = color.to_string();
            let Some(item) = &mut clip.item else {
                return;
            };
            let hl_id = format!("hl_{:x}", now_unix_ms());
            clip.hl_history.record(&item.highlights);
            let hl = Highlight {
                id: hl_id,
                start: sel.start,
                end: sel.end,
                quote: sel.quote,
                color: color.to_string(),
                note: String::new(),
                created_at: now_unix_ms(),
            };
            item.highlights.push(hl.clone());
            item.highlights.sort_by_key(|h| h.start);
            if open_note {
                clip.annotations_open = true;
            }
            (
                // 写回目标取正在展示的 item.id：切条目过渡期 clip.id 已指向新条目。
                item.id.clone(),
                hl,
                item.highlights.clone(),
                clip.tv_state.clone(),
            )
        };
        if let Some(tv) = tv_opt {
            tv.update(cx, |s, cx| s.clear_selection(cx));
        }
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(std::mem::take(&mut next_list)),
                ..Default::default()
            },
        });
        if open_note {
            self.start_edit_highlight_note(hl.id, String::new(), window, cx);
        } else {
            self.show_notice(crate::i18n::t("已添加划词高亮").into());
        }
        cx.notify();
    }

    pub fn start_edit_highlight_note(
        &mut self,
        hl_id: String,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flush_highlight_note(cx);
        let input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder(crate::i18n::t("写下你的批注，Enter 保存…"));
            if !initial.is_empty() {
                st.set_value(initial, window, cx);
            }
            st
        });
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let hl_id_sub = hl_id.clone();
        let sub = cx.subscribe_in(&input, window, move |this, ent, ev: &InputEvent, _, cx| {
            // 回车保存；点去别处（失焦）也先落盘，绝不把未提交草稿留在输入框里。
            if note_commits_on(ev) {
                let text = ent.read(cx).value().trim().to_string();
                this.commit_highlight_note(&hl_id_sub, text, cx);
            }
        });
        if let Some(clip) = &mut self.clip_reader {
            clip.editing_hl = Some((hl_id, input, sub));
        }
        cx.notify();
    }

    /// 导出/打开弹窗前把当前批注草稿落盘（未按回车的文字也不丢）。
    pub fn flush_highlight_note(&mut self, cx: &mut Context<Self>) {
        let Some((hl_id, input)) = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.editing_hl.as_ref())
            .map(|(id, input, _)| (id.clone(), input.clone()))
        else {
            return;
        };
        let text = input.read(cx).value().trim().to_string();
        self.commit_highlight_note(&hl_id, text, cx);
    }

    pub fn commit_highlight_note(&mut self, hl_id: &str, note: String, cx: &mut Context<Self>) {
        let (id, list) = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            clip.editing_hl = None;
            let Some(item) = &mut clip.item else {
                return;
            };
            let changed = item
                .highlights
                .iter()
                .find(|h| h.id == hl_id)
                .is_some_and(|h| h.note != note);
            if !changed {
                cx.notify();
                return;
            }
            clip.hl_history.record(&item.highlights);
            if let Some(h) = item.highlights.iter_mut().find(|h| h.id == hl_id) {
                h.note = note;
            }
            (item.id.clone(), item.highlights.clone())
        };
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(list),
                ..Default::default()
            },
        });
        self.show_notice(crate::i18n::t("已保存批注").into());
        cx.notify();
    }

    pub fn update_highlight_color(&mut self, hl_id: &str, color: &str, cx: &mut Context<Self>) {
        let (id, list) = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            let Some(item) = &mut clip.item else {
                return;
            };
            let changed = item
                .highlights
                .iter()
                .find(|h| h.id == hl_id)
                .is_some_and(|h| h.color != color);
            if !changed {
                cx.notify();
                return;
            }
            clip.hl_history.record(&item.highlights);
            if let Some(h) = item.highlights.iter_mut().find(|h| h.id == hl_id) {
                h.color = color.to_string();
            }
            (item.id.clone(), item.highlights.clone())
        };
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(list),
                ..Default::default()
            },
        });
        cx.notify();
    }

    pub fn delete_highlight(&mut self, hl_id: &str, cx: &mut Context<Self>) {
        let (id, list) = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            if matches!(&clip.editing_hl, Some((eid, _, _)) if eid == hl_id) {
                clip.editing_hl = None;
            }
            let Some(item) = &mut clip.item else {
                return;
            };
            clip.hl_history.record(&item.highlights);
            item.highlights.retain(|h| h.id != hl_id);
            (item.id.clone(), item.highlights.clone())
        };
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(list),
                ..Default::default()
            },
        });
        self.show_notice(crate::i18n::t("已删除高亮").into());
        cx.notify();
    }

    /// 撤销最近一次划词高亮 / 批注改动（Ctrl+Z / Cmd+Z）。
    pub fn undo_highlight_change(&mut self, cx: &mut Context<Self>) -> bool {
        let (id, next, has_more) = {
            let Some(clip) = &mut self.clip_reader else {
                return false;
            };
            let Some(item) = &mut clip.item else {
                return false;
            };
            let current = item.highlights.clone();
            let Some(prev) = clip.hl_history.undo(&current) else {
                return false;
            };
            item.highlights = prev;
            (item.id.clone(), item.highlights.clone(), clip.hl_history.can_undo())
        };
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(next),
                ..Default::default()
            },
        });
        self.show_notice(if has_more {
            crate::i18n::t("已撤销标注改动").into()
        } else {
            crate::i18n::t("已撤销到初始标注").into()
        });
        cx.notify();
        true
    }

    /// 重做被撤销的划词高亮 / 批注改动（Ctrl+Shift+Z / Ctrl+Y）。
    pub fn redo_highlight_change(&mut self, cx: &mut Context<Self>) -> bool {
        let (id, next) = {
            let Some(clip) = &mut self.clip_reader else {
                return false;
            };
            let Some(item) = &mut clip.item else {
                return false;
            };
            let current = item.highlights.clone();
            let Some(next) = clip.hl_history.redo(&current) else {
                return false;
            };
            item.highlights = next;
            (item.id.clone(), item.highlights.clone())
        };
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(next),
                ..Default::default()
            },
        });
        self.show_notice(crate::i18n::t("已重做标注改动").into());
        cx.notify();
        true
    }

    pub fn reveal_highlight(&mut self, hl_id: &str, cx: &mut Context<Self>) {
        let Some(clip) = &self.clip_reader else {
            return;
        };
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
        tv.update(cx, |state, cx| {
            let rendered = state.rendered_text();
            let hay = rendered.as_str();
            if hay.is_empty() {
                return;
            }
            ready = true;
            if let Some(range) = find_text_range(hay, &query) {
                let _ = state.reveal_range(range, cx);
            }
        });
        if ready {
            if let Some(clip) = &mut self.clip_reader {
                clip.pending_find = None;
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
        let mut out = crate::i18n::tf("# {} · 高亮标注\n\n", &[("0", format!("{}", item.title))]);
        if let Some(url) = &item.source_url {
            out.push_str(&crate::i18n::tf("> 原文：{url}\n\n", &[("url", format!("{}", url))]));
        }
        for hl in &item.highlights {
            out.push_str(&format!("> {}\n", hl.quote.replace('\n', "\n> ")));
            if !hl.note.trim().is_empty() {
                out.push_str(&crate::i18n::tf("\n批注：{}\n", &[("0", format!("{}", hl.note.trim()))]));
            }
            out.push('\n');
        }
        cx.write_to_clipboard(ClipboardItem::new_string(out));
        self.show_notice(crate::i18n::tf("已复制 {} 条高亮标注", &[("0", format!("{}", item.highlights.len()))]));
        cx.notify();
    }

    /// 剪藏右栏复制：若用户在正文里有划词选区，只复制选区；否则复制整篇（Markdown + HTML）。
    pub fn clip_reader_copy(&mut self, cx: &mut Context<Self>) -> bool {
        let selected = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.tv_state.as_ref())
            .map(|tv| tv.read(cx).selected_text())
            .filter(|s| !s.is_empty());
        if let Some(text) = selected {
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
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.show_notice(crate::i18n::t("已复制选中文字").into());
            cx.notify();
            return true;
        }
        let Some(clip) = &self.clip_reader else {
            return false;
        };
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
        let plain = match &dir {
            Some(dir) => crate::absolutize_markdown_images(markdown, dir),
            None => markdown.clone(),
        };
        let img_src = {
            let dir = dir.clone();
            move |dest: &str| match &dir {
                Some(dir) if !dest.contains("://") => crate::clipboard::file_url(&dir.join(dest)),
                _ => dest.to_string(),
            }
        };
        let html = crate::clipboard::render_html(&title, &source, markdown, img_src);
        Some((plain, html))
    }

    pub fn clip_reader_copy_markdown(&mut self, cx: &mut Context<Self>) -> bool {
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
            cx.reduce_motion(),
            Instant::now(),
        );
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
        let url = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.item.as_ref())
            .and_then(|it| it.source_url.clone())
            .or_else(|| {
                self.collection.sel_item
                    .as_ref()
                    .and_then(|(_, it, _)| it.source_url.clone())
            });
        match url.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            Some(u) => self.bg.send(Job::OpenUrl(u)),
            None => self.show_notice(crate::i18n::t("该条目没有原网页链接").into()),
        }
    }
}
