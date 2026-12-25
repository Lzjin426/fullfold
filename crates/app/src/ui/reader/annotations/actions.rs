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
        let (id, hl, tv_opt) = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            clip.pending_sel = None;
            clip.cancel_annotation_hover_wait();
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
            clip.peek_hl_id = None;
            (
                // 写回目标取正在展示的 item.id：切条目过渡期 clip.id 已指向新条目。
                item.id.clone(),
                hl,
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
                highlight_ops: vec![HighlightOp::Add(hl.clone())],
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
                // IME 组字候选确认会先派发 PressEnter；根捕获层已标记本次键属于组字，
                // 这里绝不提交批注或丢弃草稿。
                if this.window_controls.ime_key_consumed.get() {
                    return;
                }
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
        let (id, hl) = {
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
            item.highlights.push(hl.clone());
            item.highlights.sort_by_key(|h| h.start);
            (item.id.clone(), hl)
        };
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlight_ops: vec![HighlightOp::Add(hl)],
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
        let updated = (|| {
            let clip = self.clip_reader.as_mut()?;
            let item = clip.item.as_mut()?;
            let current = item.highlights.iter().find(|h| h.id == hl_id)?;
            let next_color = color.clone().unwrap_or_else(|| current.color.clone());
            let next_style = style.unwrap_or(current.style);
            let next_note = note.clone().unwrap_or_else(|| current.note.clone());
            if current.color == next_color && current.style == next_style && current.note == next_note
            {
                return None;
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
            let updated = item.highlights.iter().find(|h| h.id == hl_id).cloned()?;
            Some((item.id.clone(), updated))
        })();
        let Some((id, hl)) = updated else {
            cx.notify();
            return;
        };
        if note.is_some() {
            self.remove_annotation_draft(&id, hl_id);
        }
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlight_ops: vec![HighlightOp::Update(hl)],
                ..Default::default()
            },
        });
        cx.notify();
    }

    /// 取消当前批注编辑（取消按钮）：不落盘、只丢弃当前选段草稿（不改写已保存批注），并吃掉随后可能到达的 Blur。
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
        let (id, updated, changed) = {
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
                (article_id, None, false)
            } else {
                clip.hl_history.record(&item.highlights);
                if let Some(h) = item.highlights.iter_mut().find(|h| h.id == hl_id) {
                    h.note = note;
                }
                let updated = item.highlights.iter().find(|h| h.id == hl_id).cloned();
                (article_id, updated, true)
            }
        };
        self.remove_annotation_draft(&id, hl_id);
        let Some(updated) = updated.filter(|_| changed && !id.is_empty()) else {
            cx.notify();
            return;
        };
        self.bg.send(Job::Patch {
            id,
            patch: Patch {
                highlight_ops: vec![HighlightOp::Update(updated)],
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
        let (id, updated) = {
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
            let updated = item.highlights.iter().find(|h| h.id == hl_id).cloned();
            (item.id.clone(), updated)
        };
        self.settings.reader_hl_color = color;
        self.save_preferences();
        self.sync_clip_highlights(cx);
        if let Some(updated) = updated {
            self.bg.send(Job::Patch {
                id,
                patch: Patch {
                    highlight_ops: vec![HighlightOp::Update(updated)],
                    ..Default::default()
                },
            });
        }
        cx.notify();
    }

    pub fn update_highlight_style(
        &mut self,
        hl_id: &str,
        style: fullfold_core::highlight::HighlightStyle,
        cx: &mut Context<Self>,
    ) {
        let (id, updated) = {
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
            let updated = item.highlights.iter().find(|h| h.id == hl_id).cloned();
            (item.id.clone(), updated)
        };
        self.settings.reader_hl_style = style.as_str().to_string();
        self.save_preferences();
        self.sync_clip_highlights(cx);
        if let Some(updated) = updated {
            self.bg.send(Job::Patch {
                id,
                patch: Patch {
                    highlight_ops: vec![HighlightOp::Update(updated)],
                    ..Default::default()
                },
            });
        }
        cx.notify();
    }

    pub fn delete_highlight(&mut self, hl_id: &str, cx: &mut Context<Self>) {
        let Some((id, _list, step_id)) = self.clip_reader.as_mut()
            .and_then(|clip| clip.delete_annotation(hl_id)) else {
            return;
        };
        self.remove_annotation_draft(&id, hl_id);
        self.sync_clip_highlights(cx);
        self.bg.send(Job::Patch {
            id: id.clone(),
            patch: Patch {
                highlight_ops: vec![HighlightOp::Delete(hl_id.to_string())],
                ..Default::default()
            },
        });
        if let Some(step_id) = step_id {
            self.show_annotation_delete_toast(id, step_id);
        } else {
            self.show_undo_notice(crate::i18n::t("已删除标注").into());
        }
        cx.notify();
    }

    /// 删除标注 Toast：绑定当前文章与被删步骤，点击只撤这一条本地历史。
    fn show_annotation_delete_toast(&mut self, item_id: ItemId, step_id: u64) {
        self.interaction.import_hint = None;
        let now = web_time::Instant::now();
        self.notices.push_undo_bound(
            crate::i18n::t("已删除标注").into(),
            crate::ui::notifications::ToastUndoBinding::Annotation { item_id, step_id },
            now,
        );
    }

    /// 关闭单行浮条与临时选区，保留数据与边注卡。
    pub fn close_annotation_popover(&mut self, cx: &mut Context<Self>) {
        if let Some(clip) = &mut self.clip_reader {
            clip.pending_sel = None;
            clip.active_hl_pill_open = false;
            clip.active_hl_id = None;
            clip.peek_hl_id = None;
            clip.cancel_annotation_hover_wait();
            if let Some(tv) = clip.tv_state.clone() {
                tv.update(cx, |state, cx| state.clear_selection(cx));
            }
        }
        self.sync_clip_highlights(cx);
        cx.notify();
    }

    /// 正文点击只打开同一套浮条。抽屉仅由显式入口打开，不改变正文排版。
    pub fn activate_annotation(&mut self, hl_id: &str, cx: &mut Context<Self>) {
        self.stash_active_annotation_draft(cx);
        if let Some(clip) = &mut self.clip_reader {
            clip.open_annotation_toolbar(hl_id);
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
            clip.pending_sel = None;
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

impl ClipReaderState {
    pub(crate) fn open_annotation_toolbar(&mut self, hl_id: &str) {
        let Some(hl) = self.item.as_ref()
            .and_then(|item| item.highlights.iter().find(|h| h.id == hl_id)) else {
            return;
        };
        self.active_hl_id = Some(hl.id.clone());
        self.active_hl_color = hl.color.clone();
        self.active_hl_style = hl.style;
        self.pending_sel = None;
        self.peek_hl_id = None;
        self.cancel_annotation_hover_wait();
        self.active_hl_pill_open = true;
    }

    /// 所有删除入口共享一次历史快照，重复点击已删目标不产生空步骤。
    pub(crate) fn delete_annotation(&mut self, hl_id: &str) -> Option<(ItemId, Vec<Highlight>, Option<u64>)> {
        let item = self.item.as_mut()?;
        let index = item.highlights.iter().position(|h| h.id == hl_id)?;
        let step_id = self.hl_history.record_step(&item.highlights);
        item.highlights.remove(index);
        if matches!(&self.editing_hl, Some((eid, _, _)) if eid == hl_id) {
            self.editing_hl = None;
        }
        if self.active_hl_id.as_deref() == Some(hl_id) {
            self.active_hl_id = None;
            self.active_hl_pill_open = false;
        }
        for id in [&mut self.hovered_hl_id, &mut self.peek_hl_id, &mut self.anno_palette_id] {
            if id.as_deref() == Some(hl_id) {
                *id = None;
            }
        }
        Some((item.id.clone(), item.highlights.clone(), step_id))
    }
}
