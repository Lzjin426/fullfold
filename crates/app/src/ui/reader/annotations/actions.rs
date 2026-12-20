//! 标注写操作：创建、改色/换样式、批注编辑、删除撤销与快照同步落盘。

use super::super::*;

impl AppView {
    #[allow(clippy::too_many_arguments)]
    pub fn create_highlight_from_pending(
        &mut self,
        sel: PendingSelection,
        color: &str,
        style: fullfold_core::highlight::HighlightStyle,
        open_note: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let color = fullfold_core::highlight::normalize_color_key(color).to_string();
        let (id, hl, mut next_list, tv_opt) = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            let anchor = clip.sel_popover_pos.take();
            clip.pending_sel = None;
            clip.active_hl_color = color.clone();
            clip.active_hl_style = style;
            let Some(item) = &mut clip.item else {
                return;
            };
            let hl_id = fullfold_core::highlight::new_highlight_id();
            clip.hl_history.record(&item.highlights);
            let (prefix, suffix) = clip
                .markdown
                .as_deref()
                .map(|md| fullfold_core::highlight::context_around(md, sel.start, sel.end))
                .unwrap_or_default();
            let hl = Highlight {
                id: hl_id,
                start: sel.start,
                end: sel.end,
                quote: sel.quote,
                color,
                style,
                note: String::new(),
                created_at: now_unix_ms(),
                prefix,
                suffix,
            };
            item.highlights.push(hl.clone());
            item.highlights.sort_by_key(|h| h.start);
            clip.active_hl_id = Some(hl.id.clone());
            clip.active_hl_pill_open = !open_note;
            clip.active_hl_pill_anchor = anchor;
            clip.peek_hl_id = None;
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
        self.settings.reader_hl_color = fullfold_core::highlight::normalize_color_key(&hl.color).to_string();
        self.settings.reader_hl_style = hl.style.as_str().to_string();
        self.save_preferences();
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(std::mem::take(&mut next_list)),
                ..Default::default()
            },
        });
        if open_note {
            self.begin_annotation_note_edit(&hl.id, String::new(), window, cx);
        } else {
            self.show_notice(crate::i18n::t("已添加划词高亮").into());
        }
        cx.notify();
    }

    /// 开始编辑一条标注的批注：宽屏落右侧同行边注卡，收拢态落手边输入气泡。
    pub fn begin_annotation_note_edit(
        &mut self,
        hl_id: &str,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stash_active_annotation_draft(cx);
        let hl_id = hl_id.to_string();
        let initial = self
            .current_annotation_draft(&hl_id)
            .map(str::to_string)
            .unwrap_or(initial);
        let input = cx.new(|cx| {
            let mut st = TextareaState::new(window, cx)
                .placeholder(crate::i18n::t("写批注，回车保存"))
                .auto_grow(1, 6)
                .submit_on_enter(true);
            if !initial.is_empty() {
                st.set_value(initial, window, cx);
            }
            st
        });
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let hl_id_sub = hl_id.clone();
        let sub = cx.subscribe_in(&input, window, move |this, ent, ev: &InputEvent, _, cx| {
            // 仅 Enter（不含 Shift）保存落盘；输入实时记草稿，失焦暂存草稿不落盘。
            if matches!(ev, InputEvent::Change) {
                let text = ent.read(cx).value().to_string();
                this.update_annotation_draft_live(&hl_id_sub, text, cx);
            } else if note_commits_on(ev) {
                let text = ent.read(cx).value().trim().to_string();
                this.commit_highlight_note(&hl_id_sub, text, cx);
            } else if note_stashes_on(ev) {
                let text = ent.read(cx).value().to_string();
                this.stash_annotation_draft_for(&hl_id_sub, text, cx);
            }
        });
        if let Some(clip) = &mut self.clip_reader {
            clip.editing_hl = Some((hl_id.clone(), input, sub));
            clip.active_hl_id = Some(hl_id);
            clip.active_hl_pill_open = false;
            clip.peek_hl_id = None;
            clip.hl_note_cancel = false;
        }
        cx.notify();
    }

    /// 网页快照里新建的标注：按引文 + 上下文反查纯净正文偏移；
    /// 复杂排版锚定时保留 `0..0`，在列表里温和降级而不丢数据。
    #[allow(clippy::too_many_arguments)]
    pub fn create_highlight_from_snapshot(
        &mut self,
        quote: String,
        prefix: String,
        suffix: String,
        rel_pos: usize,
        color: String,
        style: fullfold_core::highlight::HighlightStyle,
        note: String,
        cx: &mut Context<Self>,
    ) {
        let color = fullfold_core::highlight::normalize_color_key(&color).to_string();
        let (id, mut list) = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            let markdown = clip.markdown.clone().unwrap_or_default();
            let located = fullfold_core::highlight::locate_quote(
                &markdown, &quote, &prefix, &suffix, rel_pos,
            );
            let (start, end, prefix, suffix) = match located {
                Some(range) => {
                    let (pre, suf) = fullfold_core::highlight::context_around(
                        &markdown,
                        range.start,
                        range.end,
                    );
                    (range.start, range.end, pre, suf)
                }
                None => (
                    0,
                    0,
                    prefix.chars().take(32).collect(),
                    suffix.chars().take(32).collect(),
                ),
            };
            let Some(item) = &mut clip.item else {
                return;
            };
            clip.hl_history.record(&item.highlights);
            let hl = Highlight {
                id: fullfold_core::highlight::new_highlight_id(),
                start,
                end,
                quote,
                color,
                style,
                note,
                created_at: now_unix_ms(),
                prefix,
                suffix,
            };
            item.highlights.push(hl);
            item.highlights.sort_by_key(|h| h.start);
            (item.id.clone(), item.highlights.clone())
        };
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(std::mem::take(&mut list)),
                ..Default::default()
            },
        });
        self.show_notice(crate::i18n::t("在快照中添加了标注").into());
        cx.notify();
    }

    /// 快照页修改标注的颜色 / 样式 / 批注：整组只落一次盘与一次撤销快照。
    pub fn apply_snapshot_highlight_update(
        &mut self,
        hl_id: &str,
        color: Option<String>,
        style: Option<fullfold_core::highlight::HighlightStyle>,
        note: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let color = color.map(|c| fullfold_core::highlight::normalize_color_key(&c).to_string());
        let (id, list) = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            let Some(item) = &mut clip.item else {
                return;
            };
            let Some(current) = item.highlights.iter().find(|h| h.id == hl_id) else {
                return;
            };
            let next_color = color.clone().unwrap_or_else(|| current.color.clone());
            let next_style = style.unwrap_or(current.style);
            let next_note = note.clone().unwrap_or_else(|| current.note.clone());
            if current.color == next_color && current.style == next_style && current.note == next_note
            {
                return;
            }
            clip.hl_history.record(&item.highlights);
            if let Some(color) = &color {
                clip.active_hl_color = color.clone();
            }
            if let Some(style) = style {
                clip.active_hl_style = style;
            }
            if let Some(h) = item.highlights.iter_mut().find(|h| h.id == hl_id) {
                h.color = next_color;
                h.style = next_style;
                h.note = next_note;
            }
            (item.id.clone(), item.highlights.clone())
        };
        if note.is_some() {
            self.remove_annotation_draft(&id, hl_id);
        }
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

    /// 取消当前批注编辑：不落盘、只丢弃当前选段草稿（不改写已保存批注），并吃掉随后可能到达的 Blur。
    pub fn cancel_annotation_note_edit(&mut self, cx: &mut Context<Self>) {
        let target = if let Some(clip) = &mut self.clip_reader {
            let hl_id = clip.editing_hl.as_ref().map(|(id, _, _)| id.clone());
            let article_id = clip.displayed_item_id().cloned();
            clip.hl_note_cancel = true;
            clip.editing_hl = None;
            clip.peek_hl_id = None;
            article_id.zip(hl_id)
        } else {
            None
        };
        if let Some((article_id, hl_id)) = target {
            self.remove_annotation_draft(&article_id, &hl_id);
        }
        self.sync_clip_highlights(cx);
        cx.notify();
    }

    /// 读取手边输入框内容并提交。
    pub fn commit_active_annotation_note(&mut self, cx: &mut Context<Self>) {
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
        let (id, list, changed) = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            if std::mem::take(&mut clip.hl_note_cancel) {
                clip.editing_hl = None;
                cx.notify();
                return;
            }
            // 迟到的旧输入框 Blur / Enter 不得误提交或清掉新一次编辑。
            let editing_matches = clip
                .editing_hl
                .as_ref()
                .is_some_and(|(editing_id, _, _)| editing_id == hl_id);
            if !editing_matches {
                return;
            }
            clip.editing_hl = None;
            let Some(item) = &mut clip.item else {
                return;
            };
            let article_id = item.id.clone();
            let changed = item
                .highlights
                .iter()
                .find(|h| h.id == hl_id)
                .is_some_and(|h| h.note != note);
            if !changed {
                (article_id, Vec::new(), false)
            } else {
                clip.hl_history.record(&item.highlights);
                if let Some(h) = item.highlights.iter_mut().find(|h| h.id == hl_id) {
                    h.note = note;
                }
                (article_id, item.highlights.clone(), true)
            }
        };
        self.remove_annotation_draft(&id, hl_id);
        if !changed || id.is_empty() {
            cx.notify();
            return;
        }
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlights: Some(list),
                ..Default::default()
            },
        });
        self.sync_clip_highlights(cx);
        self.show_notice(crate::i18n::t("已保存批注").into());
        cx.notify();
    }

    /// 边注卡单条复制：引文附带当前生效批注（未提交草稿一并带上并提示）。
    pub(crate) fn copy_annotation_highlight(&mut self, hl_id: &str, cx: &mut Context<Self>) {
        let lib_root = self.current_library_root();
        let live = self.active_editing_note_snapshot(cx);
        let live_ref = live.as_ref().map(|(id, text)| (id.as_str(), text.as_str()));
        let copied = {
            let Some(item) = self.clip_reader.as_ref().and_then(|c| c.item.as_ref()) else {
                return;
            };
            let Some(hl) = item.highlights.iter().find(|h| h.id == hl_id) else {
                return;
            };
            let (eff, is_draft) = self
                .annotation_drafts
                .resolve_with_live(&lib_root, &item.id, hl, live_ref);
            let (text, dc) =
                super::drafts::format_single_highlight_copy(&hl.quote, eff, is_draft);
            let notice = if dc > 0 {
                super::drafts::copy_annotations_notice(1, dc)
            } else {
                crate::i18n::t("已复制选中文本").into()
            };
            (text, notice)
        };
        cx.write_to_clipboard(ClipboardItem::new_string(copied.0));
        self.show_notice(copied.1);
        cx.notify();
    }

    pub fn update_highlight_color(&mut self, hl_id: &str, color: &str, cx: &mut Context<Self>) {
        let color = fullfold_core::highlight::normalize_color_key(color).to_string();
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
                h.color = color.clone();
            }
            clip.active_hl_color = color.clone();
            clip.active_hl_id = Some(hl_id.to_string());
            clip.anno_palette_id = None;
            (item.id.clone(), item.highlights.clone())
        };
        self.settings.reader_hl_color = color;
        self.save_preferences();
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

    pub fn update_highlight_style(
        &mut self,
        hl_id: &str,
        style: fullfold_core::highlight::HighlightStyle,
        cx: &mut Context<Self>,
    ) {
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
                .is_some_and(|h| h.style != style);
            if !changed {
                cx.notify();
                return;
            }
            clip.hl_history.record(&item.highlights);
            if let Some(h) = item.highlights.iter_mut().find(|h| h.id == hl_id) {
                h.style = style;
            }
            clip.active_hl_style = style;
            clip.active_hl_id = Some(hl_id.to_string());
            clip.active_hl_pill_open = true;
            (item.id.clone(), item.highlights.clone())
        };
        self.settings.reader_hl_style = style.as_str().to_string();
        self.save_preferences();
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
        let (id, list, prev, removed) = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            if matches!(&clip.editing_hl, Some((eid, _, _)) if eid == hl_id) {
                clip.editing_hl = None;
            }
            if clip.active_hl_id.as_deref() == Some(hl_id) {
                clip.active_hl_id = None;
                clip.active_hl_pill_open = false;
                clip.active_hl_pill_anchor = None;
            }
            if clip.hovered_hl_id.as_deref() == Some(hl_id) {
                clip.hovered_hl_id = None;
            }
            if clip.peek_hl_id.as_deref() == Some(hl_id) {
                clip.peek_hl_id = None;
            }
            if clip.anno_palette_id.as_deref() == Some(hl_id) {
                clip.anno_palette_id = None;
            }
            let Some(item) = &mut clip.item else {
                return;
            };
            let prev = item.highlights.clone();
            // 删除撤回只走全局 undo_stack + Toast（单一路径），不再双写本地历史。
            let removed = item
                .highlights
                .iter()
                .find(|h| h.id == hl_id)
                .cloned();
            item.highlights.retain(|h| h.id != hl_id);
            (item.id.clone(), item.highlights.clone(), prev, removed)
        };
        if removed.is_none() {
            return;
        }
        self.remove_annotation_draft(&id, hl_id);
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id: id.clone(),
            patch: Patch {
                highlights: Some(list),
                ..Default::default()
            },
        });
        self.push_highlight_undo(id, prev);
        self.show_undo_notice(crate::i18n::t("已删除标注").into());
        cx.notify();
    }

    /// 删除/切换等标注操作都可从顶部「撤回」或 Cmd/Ctrl+Z 恢复整组快照。
    fn push_highlight_undo(&mut self, item_id: String, highlights: Vec<Highlight>) {
        self.undo_stack.push(crate::UndoAction::HighlightsRestore {
            item_id,
            highlights,
        });
        if self.undo_stack.len() > crate::UNDO_STACK_MAX {
            self.undo_stack.remove(0);
        }
    }

    /// 关闭单行浮条与临时选区，保留数据与边注卡。
    pub fn close_annotation_popover(&mut self, cx: &mut Context<Self>) {
        if let Some(clip) = &mut self.clip_reader {
            clip.pending_sel = None;
            clip.sel_popover_pos = None;
            clip.active_hl_pill_open = false;
            clip.active_hl_pill_anchor = None;
            clip.peek_hl_id = None;
            if let Some(tv) = clip.tv_state.clone() {
                tv.update(cx, |state, cx| state.clear_selection(cx));
            }
        }
        self.sync_clip_highlights(cx);
        cx.notify();
    }

    /// 激活一条已有标注：宽屏打开单行浮条并强调右侧随文边注卡；窄窗从右侧
    /// 滑出标注抽屉并自动滚动定位到对应标注卡（不再把标注堆到正文底部）。
    pub fn activate_annotation(
        &mut self,
        hl_id: &str,
        anchor: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let open_drawer = self.settings.reader_show_annotations
            && self.clip_reader.as_ref().is_some_and(|clip| {
                clip.view_mode == ReaderViewMode::Clean
                    && clip
                        .item
                        .as_ref()
                        .is_some_and(|item| item.kind == ItemKind::Article)
            })
            && !self.margin_notes_fit_here();
        let anchor = if open_drawer {
            None
        } else {
            anchor.or_else(|| {
                let clip = self.clip_reader.as_ref()?;
                let tv = clip.tv_state.as_ref()?;
                let view = super::annotation_views(clip).into_iter().find(|v| v.id == hl_id)?;
                super::highlight_bounds(tv, view.display.as_ref()?, cx)
                    .map(|b| point(b.center().x, b.top()))
            })
        };
        let reduce_motion = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
        if let Some(clip) = &mut self.clip_reader {
            clip.active_hl_id = Some(hl_id.to_string());
            clip.pending_sel = None;
            clip.sel_popover_pos = None;
            clip.peek_hl_id = None;
            if open_drawer {
                clip.annotations_open = true;
                clip.active_hl_pill_open = false;
                clip.active_hl_pill_anchor = None;
                // 每次从正文点击都重新定位到对应卡片，避免沿用旧滚动目标。
                clip.anno_sheet_scrolled_active_id = None;
                if reduce_motion {
                    clip.anno_drawer_anim.jump(1.0);
                } else {
                    clip.anno_drawer_anim.retarget(
                        1.0,
                        super::layout::DRAWER_SLIDE_MS,
                        crate::motion::Curve::EaseOut,
                        Instant::now(),
                    );
                }
            } else {
                clip.active_hl_pill_open = true;
                clip.active_hl_pill_anchor = anchor;
            }
            if let Some(hl) = clip
                .item
                .as_ref()
                .and_then(|item| item.highlights.iter().find(|h| h.id == hl_id))
            {
                clip.active_hl_color = hl.color.clone();
                clip.active_hl_style = hl.style;
            }
        }
        self.sync_clip_highlights(cx);
        cx.notify();
    }


    pub(crate) fn highlight_restore_matches_current(&self, item_id: &str) -> bool {
        let clip = self.clip_reader.as_ref();
        let open = clip.map(|c| c.id.as_str());
        let loaded = clip.and_then(|c| c.item.as_ref()).map(|i| i.id.as_str());
        super::highlight_restore_targets_article(open, loaded, item_id)
    }

    /// UndoAction 恢复入口（由 `apply_undo_action` 调用，避免通知模块膨胀）。
    ///
    /// 返回 `false` 表示当前打开的不是目标文章：不改内存、不落盘旧文章。
    pub(crate) fn apply_highlight_restore(
        &mut self,
        item_id: ItemId,
        highlights: Vec<Highlight>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.highlight_restore_matches_current(&item_id) {
            return false;
        }
        let Some(item) = self
            .clip_reader
            .as_mut()
            .and_then(|clip| clip.item.as_mut())
            .filter(|item| item.id == item_id)
        else {
            return false;
        };
        item.highlights = highlights.clone();
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id: item_id,
            patch: Patch {
                highlights: Some(highlights),
                ..Default::default()
            },
        });
        cx.notify();
        true
    }

    /// 快照页点击已有标注：只联动激活状态，绝不打开纯净页的悬浮工具条。
    pub fn focus_annotation_from_snapshot(&mut self, hl_id: &str, cx: &mut Context<Self>) {
        let exists = self
            .clip_reader
            .as_ref()
            .and_then(|c| c.item.as_ref())
            .is_some_and(|item| item.highlights.iter().any(|h| h.id == hl_id));
        if !exists {
            return;
        }
        if let Some(clip) = &mut self.clip_reader {
            clip.active_hl_id = Some(hl_id.to_string());
            clip.active_hl_pill_open = false;
            clip.active_hl_pill_anchor = None;
            clip.pending_sel = None;
            clip.sel_popover_pos = None;
            clip.peek_hl_id = None;
            if let Some(hl) = clip
                .item
                .as_ref()
                .and_then(|item| item.highlights.iter().find(|h| h.id == hl_id))
            {
                clip.active_hl_color = hl.color.clone();
                clip.active_hl_style = hl.style;
            }
        }
        self.sync_clip_highlights(cx);
        cx.notify();
    }
}
