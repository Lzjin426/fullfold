//! 翻译与 AI：全文翻译调度、三态切换、划词轻译、列表译题与后台消息处理。
use std::collections::HashMap;
use fullfold_core::translate::{
    looks_foreign, AiPreset, EngineKind, SelectionTranslation, TranslationKey, TranslationMode,
    TranslationRecord, TranslationSecrets, TranslationSettings, TITLE_BLOCK_ID,
};
use crate::bg::{Job, TranslationRunRequest, TranslationRunSummary};
use crate::ui::reader_pane::PendingSelection;
use crate::state::translation::{
    ReaderTranslationState, SelectionTranslationUi, TranslationStatus,
};
use crate::*;
impl AppView {
    fn translation_key_for_reader(&self) -> Option<TranslationKey> {
        let tr = &self.translation.reader;
        let clip_id = tr.clip_id.clone()?;
        Some(TranslationKey {
            clip_id,
            content_hash: tr.content_hash.clone(),
            target_lang: tr.target_lang.clone(),
            engine_key: tr.engine_key.clone(),
        })
    }
    fn translation_key_matches(&self, key: &TranslationKey) -> bool {
        let tr = &self.translation.reader;
        tr.clip_id.as_deref() == Some(key.clip_id.as_str())
            && tr.content_hash == key.content_hash
            && tr.target_lang == key.target_lang
            && tr.engine_key == key.engine_key
    }
    /// 文章提交到阅读器后准备翻译状态并读取本地缓存（离线 0 秒命中）。
    pub(crate) fn translation_prepare_for_article(
        &mut self,
        clip_id: &ItemId,
        markdown: &str,
        cx: &mut Context<Self>,
    ) {
        self.translation
            .reader
            .reset_for_clip(clip_id, markdown, &self.settings.translation);
        self.translation.sel = SelectionTranslationUi::default();
        let target = self.settings.translation.target_lang_code();
        let foreign = looks_foreign(markdown, &target);
        self.translation.reader.pending_auto_start =
            self.settings.translation.auto_translate && foreign;
        self.translation.reader.status = TranslationStatus::LoadingCache;
        if let Some(key) = self.translation_key_for_reader() {
            self.bg.send(Job::TranslationLoad {
                request_id: self.translation.reader.request_id,
                key,
            });
        }
        self.translation_request_titles(cx);
    }
    /// 打开设置 › 翻译与 AI。
    pub(crate) fn translation_open_settings(&mut self, cx: &mut Context<Self>) {
        self.translation_close_menu(cx);
        self.open_settings(crate::ui::settings_modal::SettingsTab::Translation, cx);
    }
    /// 顶栏「译」按钮：展开/收起锚定菜单。
    pub(crate) fn translation_toggle_menu(&mut self, cx: &mut Context<Self>) {
        if !self.translation.reader.menu_open
            && self
                .translation
                .reader
                .menu_closed_at
                .is_some_and(|t| t.elapsed().as_millis() < 120)
        {
            self.translation.reader.menu_closed_at = None;
            return;
        }
        let next = !self.translation.reader.menu_open;
        self.translation.reader.menu_closed_at = None;
        if next {
            self.dismiss_transient_overlays();
            self.close_reader_find_silent(cx);
            if let Some(clip) = &mut self.clip_reader {
                clip.typography_open = false;
                clip.archive_confirm_open = false;
            }
        }
        self.translation.reader.menu_open = next;
        cx.notify();
    }
    /// 关闭翻译菜单并归还焦点。
    pub(crate) fn translation_close_menu(&mut self, cx: &mut Context<Self>) {
        if self.translation.reader.menu_open {
            self.translation.reader.menu_open = false;
            self.translation.reader.menu_closed_at = Some(Instant::now());
            cx.notify();
        }
    }
    /// 切换显示模式（原文 / 双语 / 仅译文）；无译文时自动触发翻译。
    pub(crate) fn translation_set_mode(&mut self, mode: TranslationMode, cx: &mut Context<Self>) {
        self.translation.reader.mode = mode;
        self.translation.reader.menu_open = false;
        let has_tr = self.translation.reader.has_translations();
        let busy = self.translation.reader.status.is_busy();
        if mode != TranslationMode::Original && !has_tr && !busy {
            self.translation_start(false, cx);
            return;
        }
        self.translation_rebuild_display(cx);
        cx.notify();
    }

    /// 切换引擎：未配 Key 自动引导去设置；已配置立即对当前文章生效。
    pub(crate) fn translation_select_engine(&mut self, kind: EngineKind, cx: &mut Context<Self>) {
        let mut settings = self.settings.translation.clone();
        settings.engine = kind.as_str().to_string();
        settings.normalize();
        if !self.translation.secrets.is_configured(&settings) {
            self.show_notice(
                crate::i18n::t("请先在「设置 › 翻译与 AI」中配置该引擎的 API Key").into(),
            );
            self.translation_open_settings(cx);
            return;
        }
        self.settings.translation = settings.clone();
        self.save_preferences();
        // 当前文章按新引擎缓存键重新加载缓存并立即生效。
        self.translation.reload_for_engine(&settings, cx, |this, key, request_id| {
            this.bg.send(Job::TranslationLoad { request_id, key });
        });
        if self.translation.reader.clip_id.is_some() {
            let key = self.translation_key_for_reader();
            if let Some(key) = key {
                self.translation.reader.request_id = self.translation.reader.request_id.wrapping_add(1);
                let rid = self.translation.reader.request_id;
                self.bg.send(Job::TranslationLoad { request_id: rid, key });
            }
        }
        self.translation_rebuild_display(cx);
        cx.notify();
    }

    /// 开始（或重新翻译）当前文章全文翻译。
    pub(crate) fn translation_start(&mut self, force_refresh: bool, cx: &mut Context<Self>) {
        let Some(item) = self.clip_reader.as_ref().and_then(|c| c.item.clone()) else {
            return;
        };
        if item.kind != ItemKind::Article || self.clip_reader.as_ref().and_then(|c| c.markdown.clone()).is_none() {
            return;
        }
        let mut settings = self.settings.translation.clone();
        settings.normalize();
        if !self.translation.secrets.is_configured(&settings) {
            self.show_notice(
                crate::i18n::t("请先在「设置 › 翻译与 AI」中配置该引擎的 API Key").into(),
            );
            self.translation_open_settings(cx);
            return;
        }
        let target = settings.target_lang_code();
        let engine_key = settings.engine_key();
        {
            let tr = &mut self.translation.reader;
            if tr.clip_id.is_none() {
                return;
            }
            if tr.mode == TranslationMode::Original {
                tr.mode = if settings.default_mode == "translation" {
                    TranslationMode::TranslationOnly
                } else {
                    TranslationMode::Bilingual
                };
            }
            tr.target_lang = target.clone();
            tr.engine_key = engine_key.clone();
            tr.request_id = tr.request_id.wrapping_add(1);
            tr.retranslating = force_refresh;
            tr.done_batches = 0;
            tr.failed.clear();
            if force_refresh {
                tr.translations.clear();
                tr.has_any = false;
            }
            let pending_blocks = tr
                .blocks
                .iter()
                .filter(|b| b.translatable && (force_refresh || !tr.translations.contains_key(&b.id)))
                .count()
                + usize::from(force_refresh || !tr.translations.contains_key(TITLE_BLOCK_ID));
            tr.total_batches = pending_blocks.div_ceil(4).max(1);
            tr.status = TranslationStatus::Translating { done: 0, total: tr.total_batches };
            tr.menu_open = false;
        }
        let visible_block_ids = self.translation_visible_block_ids(cx);
        let Some(key) = self.translation_key_for_reader() else {
            return;
        };
        let request_id = self.translation.reader.request_id;
        let blocks = self.translation.reader.blocks.clone();
        let request = TranslationRunRequest {
            key,
            blocks,
            title: Some(item.title.clone()).filter(|t| !t.trim().is_empty()),
            visible_block_ids,
            batch_size: 4,
            concurrency: settings.concurrency(),
            force_refresh,
            settings,
            secrets: self.translation.secrets.clone(),
        };
        self.bg.send(Job::TranslationRun {
            request_id,
            request,
        });
        self.translation_rebuild_display(cx);
        cx.notify();
    }

    fn translation_visible_block_ids(&self, cx: &Context<Self>) -> Vec<String> {
        let tr = &self.translation.reader;
        let Some(tv) = self.clip_reader.as_ref().and_then(|c| c.tv_state.clone()) else {
            return Vec::new();
        };
        let top = tv.read(cx).list_state().logical_scroll_top().item_ix;
        let leading = usize::from(
            self.clip_reader
                .as_ref()
                .and_then(|c| c.item.as_ref())
                .is_some_and(crate::ui::reader_pane::head_block::include_reader_head),
        );
        let start = top.saturating_sub(leading);
        let translatable: Vec<&fullfold_core::translate::ArticleBlock> =
            tr.blocks.iter().filter(|b| b.translatable).collect();
        translatable
            .iter()
            .skip(start)
            .take(4)
            .map(|b| b.id.clone())
            .collect()
    }

    /// 单段失败原地重试（复用管线，仅缺失块发请求）。
    pub(crate) fn translation_retry_block(&mut self, block_id: String, cx: &mut Context<Self>) {
        self.translation.reader.failed.remove(&block_id);
        self.translation_start(false, cx);
    }

    /// 用当前译文状态重建阅读器展示（原文/双语/仅译文 0 延迟切换）。
    pub(crate) fn translation_rebuild_display(&mut self, cx: &mut Context<Self>) {
        let Some((display, indent_map, toc, tv)) = (|| {
            let clip = self.clip_reader.as_ref()?;
            let md = clip.markdown.clone()?;
            let tr = &self.translation.reader;
            let (display, map, toc) = if tr.clip_id.as_deref() == Some(clip.id.as_str()) {
                let input = crate::ui::reader_pane::translation_blocks::TranslationDisplayInput {
                    blocks: &tr.blocks,
                    translations: &tr.translations,
                    failed: &tr.failed,
                    mode: tr.mode,
                };
                Self::build_reader_display_translated(
                    clip.item.as_ref(),
                    &md,
                    self.settings.reader_indent,
                    &input,
                )
            } else {
                Self::build_reader_display(clip.item.as_ref(), &md, self.settings.reader_indent)
            };
            Some((display, map, toc, clip.tv_state.clone()))
        })() else {
            return;
        };
        if let Some(tv) = tv {
            if let Some(clip) = &mut self.clip_reader {
                clip.display_markdown = Some(display.clone());
                clip.indent_map = indent_map;
                clip.toc = toc;
                if let Some(cur) = clip.toc_current
                    && cur >= clip.toc.len()
                {
                    clip.toc_current = None;
                }
                clip.hl_sync_pending = true;
            }
            tv.update(cx, |state, cx| state.set_text(&display, cx));
            self.sync_clip_highlights(cx);
            cx.notify();
        } else {
            self.rebuild_clip_text_view(cx);
        }
    }

    /// 请求刷新剪藏列表译题（带缓存标记避免重复）。
    pub(crate) fn translation_request_titles(&mut self, _cx: &mut Context<Self>) {
        let lang = self.settings.translation.target_lang_code();
        if self.translation.titles_pending && self.translation.titles_lang == lang {
            return;
        }
        self.translation.titles_pending = true;
        self.translation.titles_lang = lang.clone();
        self.translation.titles_request_id =
            self.translation.titles_request_id.wrapping_add(1);
        self.bg.send(Job::TranslationTitles {
            request_id: self.translation.titles_request_id,
            target_lang: lang,
        });
    }

    /// 请求本地译文缓存占用。
    pub(crate) fn translation_request_cache_info(&mut self) {
        self.translation.cache_pending = true;
        self.translation.cache_request_id = self.translation.cache_request_id.wrapping_add(1);
        self.bg.send(Job::TranslationCacheInfo {
            request_id: self.translation.cache_request_id,
        });
    }

    /// 清理译文缓存（仅独立译文表；由界面二次确认后调用）。
    pub(crate) fn translation_clear_cache(&mut self) {
        self.translation.cache_confirm = false;
        self.translation.cache_request_id = self.translation.cache_request_id.wrapping_add(1);
        self.bg.send(Job::TranslationCacheClear {
            request_id: self.translation.cache_request_id,
        });
    }

    /// 测试当前引擎连接。
    pub(crate) fn translation_test_connection(&mut self) {
        let mut settings = self.settings.translation.clone();
        settings.normalize();
        self.translation.test.pending = true;
        self.translation.test.result = None;
        self.translation.test.request_id = self.translation.test.request_id.wrapping_add(1);
        self.bg.send(Job::TranslationTest {
            request_id: self.translation.test.request_id,
            settings,
            secrets: self.translation.secrets.clone(),
        });
    }

    /// 保存凭据到独立受限权限文件（绝不写入 settings.json / 日志）。
    pub(crate) fn save_translation_secrets(&mut self) {
        #[cfg(not(target_family = "wasm"))]
        fullfold_core::translate::credentials::save_for_edition(
            crate::edition::current(),
            &self.translation.secrets,
        );
        crate::crash_scrub::set_translation_secrets(self.translation.secrets.all_values());
    }

    /// 修改翻译设置并持久化（设置页统一入口）。
    pub(crate) fn update_translation_settings(
        &mut self,
        update: impl FnOnce(&mut TranslationSettings),
        cx: &mut Context<Self>,
    ) {
        let before_engine = self.settings.translation.engine_key();
        let before_lang = self.settings.translation.target_lang_code();
        update(&mut self.settings.translation);
        self.settings.translation.normalize();
        self.save_preferences();
        let after_engine = self.settings.translation.engine_key();
        let after_lang = self.settings.translation.target_lang_code();
        if before_lang != after_lang {
            self.translation.titles.clear();
            self.translation_request_titles(cx);
        }
        if before_engine != after_engine
            && self.translation.reader.clip_id.is_some()
            && self.translation.secrets.is_configured(&self.settings.translation)
        {
            self.translation_select_engine(self.settings.translation.engine_kind(), cx);
            return;
        }
        cx.notify();
    }

    // ---------- 划词轻译 ----------

    /// 打开/展开划词轻译气泡并请求后台翻译。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn translation_open_selection(
        &mut self,
        quote: String,
        context: String,
        highlight_id: Option<String>,
        start: usize,
        end: usize,
        cx: &mut Context<Self>,
    ) {
        let quote = quote.trim().to_string();
        if quote.is_empty() {
            return;
        }
        let mut settings = self.settings.translation.clone();
        settings.normalize();
        let sel = &mut self.translation.sel;
        sel.request_id = sel.request_id.wrapping_add(1);
        sel.open = true;
        sel.quote = quote.clone();
        sel.context = context.clone();
        sel.highlight_id = highlight_id;
        sel.selection_start = start;
        sel.selection_end = end;
        sel.loading = true;
        sel.result = None;
        sel.error = None;
        let request_id = sel.request_id;
        let now = Instant::now();
        let reduce = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
        if reduce {
            sel.anim.jump(1.0);
        } else {
            sel.anim.retarget(1.0, 220.0, crate::motion::Curve::CssEase, now);
        }
        if !self.translation.secrets.is_configured(&settings) {
            let sel = &mut self.translation.sel;
            sel.loading = false;
            sel.error = Some(crate::i18n::t("请先配置翻译引擎").to_string());
            cx.notify();
            return;
        }
        let clip_id = self
            .clip_reader
            .as_ref()
            .map(|c| c.id.clone())
            .unwrap_or_default();
        self.bg.send(Job::TranslationSelection {
            request_id,
            clip_id,
            text: quote,
            context,
            settings,
            secrets: self.translation.secrets.clone(),
        });
        cx.notify();
    }

    /// 关闭划词轻译气泡（保留内容播放退场动画）并归还焦点。
    pub(crate) fn translation_close_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sel = &mut self.translation.sel;
        if !sel.open && sel.anim.value(Instant::now()) <= 0.001 {
            return;
        }
        sel.open = false;
        sel.loading = false;
        sel.request_id = sel.request_id.wrapping_add(1);
        let now = Instant::now();
        if cx.reduce_motion() || !crate::motion::ui_motion_enabled() {
            sel.anim.jump(0.0);
        } else {
            sel.anim.retarget(0.0, 160.0, crate::motion::Curve::CssEase, now);
        }
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    /// 复制划词轻译结果。
    pub(crate) fn translation_copy_selection(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self
            .translation
            .sel
            .result
            .as_ref()
            .map(|r| r.translation.clone())
            .filter(|t| !t.trim().is_empty())
        else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_notice(crate::i18n::t("已复制译文").into());
        cx.notify();
    }

    /// 把轻译译文存为当前文章的批注。
    pub(crate) fn translation_save_selection_as_note(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(translation) = self
            .translation
            .sel
            .result
            .as_ref()
            .map(|r| r.translation.trim().to_string())
            .filter(|t| !t.is_empty())
        else {
            return;
        };
        let hl_id = self.translation.sel.highlight_id.clone();
        let mut patched: Option<(ItemId, Vec<Highlight>)> = None;
        {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            let Some(item) = &mut clip.item else {
                return;
            };
            if let Some(id) = hl_id {
                if item.highlights.iter().any(|h| h.id == id) {
                    clip.hl_history.record(&item.highlights);
                    if let Some(hl) = item.highlights.iter_mut().find(|h| h.id == id) {
                        hl.note = translation;
                    }
                    patched = Some((item.id.clone(), item.highlights.clone()));
                }
            } else {
                let fallback = PendingSelection {
                    start: self.translation.sel.selection_start,
                    end: self.translation.sel.selection_end,
                    quote: self.translation.sel.quote.clone(),
                };
                let sel = clip.pending_sel.clone().unwrap_or(fallback);
                if sel.start >= sel.end || sel.quote.trim().is_empty() {
                    return;
                }
                let md = clip.markdown.clone().unwrap_or_default();
                let (prefix, suffix) =
                    fullfold_core::highlight::context_around(&md, sel.start, sel.end);
                let color = clip.active_hl_color.clone();
                let style = clip.active_hl_style;
                clip.hl_history.record(&item.highlights);
                let hl = Highlight {
                    id: fullfold_core::highlight::new_highlight_id(),
                    start: sel.start,
                    end: sel.end,
                    quote: sel.quote,
                    color,
                    style,
                    note: translation,
                    created_at: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0),
                    prefix,
                    suffix,
                };
                item.highlights.push(hl);
                item.highlights.sort_by_key(|h| h.start);
                clip.pending_sel = None;
                clip.active_hl_id = Some(item.highlights.last().map(|h| h.id.clone()).unwrap_or_default());
                patched = Some((item.id.clone(), item.highlights.clone()));
            }
        }
        if let Some((id, highlights)) = patched {
            self.sync_clip_highlights(cx);
            self.bg.send(Job::Patch {
                id,
                patch: Patch {
                    highlights: Some(highlights),
                    ..Default::default()
                },
            });
            self.show_notice(crate::i18n::t("已存为批注").into());
        }
        self.translation_close_selection(window, cx);
    }

    /// 后台翻译消息统一入口（由 `handle_msg` 分发）。
    pub(crate) fn handle_translation_message(&mut self, msg: Msg, cx: &mut Context<Self>) {
        match msg {
            Msg::TranslationLoaded { key, result, .. } => {
                if !self.translation_key_matches(&key) {
                    return;
                }
                if let Ok(rows) = result {
                    for row in rows {
                        if row.item_kind == "title" || row.item_id == TITLE_BLOCK_ID {
                            if !row.translated_text.trim().is_empty() {
                                self.translation
                                    .reader
                                    .translations
                                    .insert(TITLE_BLOCK_ID.to_string(), row.translated_text);
                                self.translation.reader.has_any = true;
                            }
                        } else if !row.translated_text.trim().is_empty() {
                            self.translation
                                .reader
                                .translations
                                .insert(row.item_id, row.translated_text);
                            self.translation.reader.has_any = true;
                        }
                    }
                }
                let auto = self.translation.reader.pending_auto_start;
                self.translation.reader.pending_auto_start = false;
                let missing = self.translation_missing_blocks();
                if auto && missing {
                    self.translation_start(false, cx);
                } else {
                    self.translation.reader.status = if self.translation.reader.has_translations() {
                        if self.translation.reader.all_done() {
                            TranslationStatus::Ready
                        } else {
                            TranslationStatus::Idle
                        }
                    } else {
                        TranslationStatus::Idle
                    };
                    if self.translation.reader.has_translations() {
                        self.translation_rebuild_display(cx);
                    }
                }
                cx.notify();
            }
            Msg::TranslationBatch {
                request_id,
                key,
                block_ids,
                translations,
                error,
            } => {
                if request_id != self.translation.reader.request_id
                    || !self.translation_key_matches(&key)
                {
                    return;
                }
                match error {
                    Some(err) => self.translation.reader.apply_batch_error(&block_ids, &err),
                    None => self.translation.reader.apply_batch(&block_ids, &translations),
                }
                let total = self.translation.reader.total_batches.max(1);
                self.translation.reader.status = TranslationStatus::Translating {
                    done: self.translation.reader.done_batches,
                    total,
                };
                self.translation_rebuild_display(cx);
                cx.notify();
            }
            Msg::TranslationFinished {
                request_id,
                key,
                result,
            } => {
                if request_id != self.translation.reader.request_id
                    || !self.translation_key_matches(&key)
                {
                    return;
                }
                self.translation.reader.retranslating = false;
                match result {
                    Ok(summary) => self.apply_translation_finished(summary, cx),
                    Err(err) => {
                        self.translation.reader.status = TranslationStatus::Failed(err);
                    }
                }
                self.translation_rebuild_display(cx);
                cx.notify();
            }
            Msg::TranslationSelectionDone {
                request_id,
                clip_id,
                result,
            } => {
                let current_clip = self.clip_reader.as_ref().map(|c| c.id.clone());
                if request_id != self.translation.sel.request_id
                    || current_clip.as_deref() != Some(clip_id.as_str())
                {
                    return;
                }
                let sel = &mut self.translation.sel;
                sel.loading = false;
                match result {
                    Ok(value) => {
                        sel.result = Some(value);
                        sel.error = None;
                    }
                    Err(err) => {
                        sel.error = Some(err);
                        sel.result = None;
                    }
                }
                cx.notify();
            }
            Msg::TranslationTestDone { request_id, result } => {
                if request_id != self.translation.test.request_id {
                    return;
                }
                self.translation.test.pending = false;
                self.translation.test.result = Some(result);
                cx.notify();
            }
            Msg::TranslationTitlesLoaded {
                request_id,
                target_lang,
                titles,
            } => {
                if request_id != self.translation.titles_request_id {
                    return;
                }
                self.translation.titles_pending = false;
                if target_lang == self.settings.translation.target_lang_code() {
                    self.translation.titles = titles;
                    self.collection.layout_sig = (255, 0, 0, 0, false);
                    cx.notify();
                }
            }
            Msg::TranslationCacheInfo { request_id, result } => {
                if request_id != self.translation.cache_request_id {
                    return;
                }
                self.translation.cache_pending = false;
                if let Ok(usage) = result {
                    self.translation.cache_usage = Some(usage);
                }
                cx.notify();
            }
            Msg::TranslationCacheCleared { request_id, result } => {
                if request_id != self.translation.cache_request_id {
                    return;
                }
                match result {
                    Ok(freed) => {
                        self.translation.cache_usage = Some(0);
                        self.translation.titles.clear();
                        self.show_notice(
                            crate::i18n::tf(
                                "已清理译文缓存（释放 {size}）",
                                &[("size", crate::state::translation::format_bytes(freed))],
                            )
                            .into(),
                        );
                    }
                    Err(err) => self.show_notice(
                        crate::i18n::tf("清理译文缓存失败：{err}", &[("err", err)]).into(),
                    ),
                }
                cx.notify();
            }
            _ => {}
        }
    }

    fn translation_missing_blocks(&self) -> bool {
        let tr = &self.translation.reader;
        tr.blocks
            .iter()
            .any(|b| b.translatable && !tr.translations.contains_key(&b.id))
    }

    fn apply_translation_finished(&mut self, summary: TranslationRunSummary, cx: &mut Context<Self>) {
        let tr = &mut self.translation.reader;
        tr.failed.clear();
        for (ids, err) in &summary.failed_batches {
            for id in ids {
                if id != TITLE_BLOCK_ID {
                    tr.failed.insert(id.clone(), err.clone());
                }
            }
        }
        tr.total_batches = summary.requests.max(tr.total_batches).max(1);
        tr.done_batches = tr.total_batches;
        tr.status = if tr.has_translations() {
            TranslationStatus::Ready
        } else if let Some((_, err)) = summary.failed_batches.first() {
            TranslationStatus::Failed(err.clone())
        } else {
            TranslationStatus::Ready
        };
        if let Some(title) = summary.title_translation.clone() {
            if let Some(clip_id) = tr.clip_id.clone() {
                self.translation.titles.insert(clip_id, title);
                self.collection.layout_sig = (255, 0, 0, 0, false);
            }
        }
        let _ = cx;
    }
}

/// 切换引擎时重载缓存并重置文章译文（供 `translation_select_engine` 使用）。
impl crate::state::translation::TranslationState {
    pub(crate) fn reload_for_engine(
        &mut self,
        settings: &TranslationSettings,
        _cx: &mut Context<AppView>,
        _send: impl FnMut(&mut AppView, TranslationKey, u64),
    ) {
        let tr = &mut self.reader;
        if tr.clip_id.is_none() {
            return;
        }
        tr.translations.clear();
        tr.failed.clear();
        tr.has_any = false;
        tr.target_lang = settings.target_lang_code();
        tr.engine_key = settings.engine_key();
        tr.request_id = tr.request_id.wrapping_add(1);
        tr.status = TranslationStatus::LoadingCache;
        tr.pending_auto_start = true;
        tr.done_batches = 0;
        tr.total_batches = 0;
    }
}

/// 预设切换时的默认填充（供设置页与测试复用）。
pub(crate) fn apply_ai_preset(settings: &mut TranslationSettings, preset: AiPreset) {
    crate::state::translation::TranslationState::apply_preset_defaults(settings, preset);
}

/// 当前选择轻译结果的辅助读取。
pub(crate) fn selection_result_text(sel: &SelectionTranslationUi) -> Option<&SelectionTranslation> {
    sel.result.as_ref()
}
