//! 翻译相关后台任务：本地缓存读写、视口优先并发翻译、划词轻译、测试连接与缓存统计。

#![cfg(not(target_family = "wasm"))]

use std::collections::HashMap;

use fullfold_core::translate::engine::{test_connection, EngineEndpoints, HttpProvider};
use fullfold_core::translate::pipeline::{
    run_pipeline, PipelineRequest, TranslationCacheBackend,
};
use fullfold_core::translate::{
    redact_text, TranslationKey, TranslationRecord, TranslationSecrets,
};

use super::{Job, Msg, MsgSink, SharedBackend, TranslationRunRequest, TranslationRunSummary, Worker};

struct BackendTranslationCache(SharedBackend);

impl TranslationCacheBackend for BackendTranslationCache {
    fn load_translations(&self, key: &TranslationKey) -> Result<HashMap<String, String>, String> {
        self.0
            .translation_load(key)
            .map(|rows| {
                rows.into_iter()
                    .map(|row| (row.item_id, row.translated_text))
                    .collect()
            })
            .map_err(|e| e.to_string())
    }

    fn save_translations(
        &self,
        key: &TranslationKey,
        rows: &[TranslationRecord],
    ) -> Result<(), String> {
        self.0.translation_save(key, rows).map_err(|e| e.to_string())
    }
}

impl Worker {
    pub(super) fn run_translation(&mut self, job: Job) {
        match job {
            Job::TranslationLoad { request_id, key } => {
                let result = match &self.backend {
                    Some(backend) => backend
                        .translation_load(&key)
                        .map_err(|e| e.to_string()),
                    None => Err(crate::i18n::t("尚未打开图库").to_string()),
                };
                let _ = self.tx.send(Msg::TranslationLoaded {
                    request_id,
                    key,
                    result,
                });
            }
            Job::TranslationRun { request_id, request } => {
                let tx = self.tx.clone();
                let backend = self.backend.clone();
                std::thread::spawn(move || {
                    run_full_translation(tx, backend, request_id, request);
                });
            }
            Job::TranslationSelection {
                request_id,
                clip_id,
                text,
                context,
                settings,
                secrets,
            } => {
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let values = secrets.all_values();
                    let provider = HttpProvider::new(settings, secrets);
                    let result = provider
                        .translate_selection(&text, &context)
                        .map_err(|e| redact_text(&e.to_string(), &values));
                    let _ = tx.send(Msg::TranslationSelectionDone {
                        request_id,
                        clip_id,
                        result,
                    });
                });
            }
            Job::TranslationTest {
                request_id,
                settings,
                secrets,
            } => {
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let values = secrets.all_values();
                    let result =
                        test_connection(&settings, &secrets, EngineEndpoints::default())
                            .map_err(|e| redact_text(&e.to_string(), &values));
                    let _ = tx.send(Msg::TranslationTestDone { request_id, result });
                });
            }
            Job::TranslationTitles {
                request_id,
                target_lang,
            } => {
                let titles = match &self.backend {
                    Some(backend) => backend
                        .translation_titles(&target_lang)
                        .unwrap_or_default(),
                    None => HashMap::new(),
                };
                let _ = self.tx.send(Msg::TranslationTitlesLoaded {
                    request_id,
                    target_lang,
                    titles,
                });
            }
            Job::TranslationCacheInfo { request_id } => {
                let result = match &self.backend {
                    Some(backend) => backend.translation_cache_usage().map_err(|e| e.to_string()),
                    None => Err(crate::i18n::t("尚未打开图库").to_string()),
                };
                let _ = self.tx.send(Msg::TranslationCacheInfo { request_id, result });
            }
            Job::TranslationCacheClear { request_id } => {
                let result = match &self.backend {
                    Some(backend) => backend.translation_cache_clear().map_err(|e| e.to_string()),
                    None => Err(crate::i18n::t("尚未打开图库").to_string()),
                };
                let _ = self.tx.send(Msg::TranslationCacheCleared { request_id, result });
            }
            _ => {}
        }
    }
}

fn run_full_translation(
    tx: MsgSink,
    backend: Option<SharedBackend>,
    request_id: u64,
    request: TranslationRunRequest,
) {
    let key = request.key.clone();
    let Some(backend) = backend else {
        let _ = tx.send(Msg::TranslationFinished {
            request_id,
            key,
            result: Err(crate::i18n::t("尚未打开图库").to_string()),
        });
        return;
    };
    let secrets: TranslationSecrets = request.secrets.clone();
    let values = secrets.all_values();
    let provider = HttpProvider::new(request.settings.clone(), secrets);
    let cache = BackendTranslationCache(backend);
    let pipeline_request = PipelineRequest {
        key: key.clone(),
        blocks: request.blocks,
        title: request.title,
        visible_block_ids: request.visible_block_ids,
        batch_size: request.batch_size,
        concurrency: request.concurrency,
        force_refresh: request.force_refresh,
    };
    let tx_event = tx.clone();
    let key_event = key.clone();
    let result = run_pipeline(&pipeline_request, &provider, &cache, &move |event| {
        let _ = tx_event.send(Msg::TranslationBatch {
            request_id,
            key: key_event.clone(),
            block_ids: event.block_ids,
            translations: event.translations,
            error: event.error,
        });
    });
    let result = match result {
        Ok(outcome) => Ok(TranslationRunSummary {
            failed_block_ids: outcome.failed_block_ids,
            failed_batches: outcome
                .failed_batches
                .into_iter()
                .map(|(ids, err)| (ids, redact_text(&err, &values)))
                .collect(),
            requests: outcome.requests,
            translations_count: outcome.translations.len(),
            title_translation: outcome.title_translation,
        }),
        Err(err) => Err(redact_text(&err, &values)),
    };
    let _ = tx.send(Msg::TranslationFinished {
        request_id,
        key,
        result,
    });
}
