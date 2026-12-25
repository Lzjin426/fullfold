//! 翻译后台消息处理（从 translation_actions 拆出以守住单文件体量红线）。

use crate::bg::TranslationRunSummary;
use crate::state::translation::TranslationStatus;
use fullfold_core::translate::{TranslationKey, TITLE_BLOCK_ID};
use crate::*;

impl AppView {
    fn translation_key_matches(&self, key: &TranslationKey) -> bool {
        let tr = &self.translation.reader;
        tr.clip_id.as_deref() == Some(key.clip_id.as_str())
            && tr.content_hash == key.content_hash
            && tr.target_lang == key.target_lang
            && tr.engine_key == key.engine_key
    }

    /// 后台翻译消息统一入口（由 `handle_msg` 分发）。
    pub(crate) fn handle_translation_message(&mut self, msg: Msg, cx: &mut Context<Self>) {
        match msg {
            Msg::TranslationLoaded {
                request_id,
                key,
                result,
            } => {
                if request_id != self.translation.reader.request_id
                    || !self.translation_key_matches(&key)
                {
                    return;
                }
                let mut had_title = false;
                if let Ok(rows) = result {
                    for row in rows {
                        if row.item_kind == "title" || row.item_id == TITLE_BLOCK_ID {
                            if !row.translated_text.trim().is_empty() {
                                had_title = true;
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
                if !had_title && self.translation.titles.remove(&key.clip_id).is_some() {
                    self.collection.layout_sig = (255, 0, 0, 0, false);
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
                // 翻译缓存跨窗实时同步：因同伴广播重载时抑制回环，否则通知主窗/其它独立窗。
                if self.translation.sync_echo {
                    self.translation.sync_echo = false;
                } else {
                    self.broadcast_reader_translation_sync(&key.clip_id, cx);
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
                if !self.translation.sync_echo {
                    self.broadcast_reader_translation_sync(&key.clip_id, cx);
                }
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
                if let Some(retry_id) = self.translation.reader.retry_block_id.clone() {
                    match result {
                        Ok(summary) if summary.cancelled => {
                            self.translation.reader.retry_block_id = None;
                            self.translation.reader.status = if self
                                .translation
                                .reader
                                .has_translations()
                            {
                                TranslationStatus::Ready
                            } else {
                                TranslationStatus::Idle
                            };
                        }
                        Ok(summary) => self.translation.reader.finish_block_retry(
                            &retry_id,
                            &summary.failed_batches,
                            None,
                        ),
                        Err(err) => self.translation.reader.finish_block_retry(
                            &retry_id,
                            &[],
                            Some(&err),
                        ),
                    }
                    self.translation_rebuild_display(cx);
                    if !self.translation.sync_echo {
                        self.broadcast_reader_translation_sync(&key.clip_id, cx);
                    }
                    cx.notify();
                    return;
                }
                match result {
                    Ok(summary) if summary.cancelled => {
                        self.translation.reader.status = TranslationStatus::Idle;
                        self.translation.reader.done_batches = 0;
                        self.translation.reader.total_batches = 0;
                    }
                    Ok(summary) => self.apply_translation_finished(summary, cx),
                    Err(err) => {
                        self.translation.reader.status = TranslationStatus::Failed(err);
                    }
                }
                self.translation_rebuild_display(cx);
                if !self.translation.sync_echo {
                    self.broadcast_reader_translation_sync(&key.clip_id, cx);
                }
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
                engine_key,
                titles,
            } => {
                if request_id != self.translation.titles_request_id {
                    return;
                }
                self.translation.titles_pending = false;
                if target_lang == self.settings.translation.target_lang_code()
                    && engine_key == self.settings.translation.engine_key()
                {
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
                        crate::app::translation_helpers::clear_reader_translation(
                            &mut self.translation.reader,
                        );
                        self.translation_rebuild_display(cx);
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
