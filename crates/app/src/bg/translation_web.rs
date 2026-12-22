//! 网页演示版（wasm）的翻译任务即时回包：不弹不可用提示、不永久卡在读取缓存。

use std::collections::HashMap;

use super::{Job, Msg, MsgSink, TranslationRunSummary};

/// 若是翻译类任务则立即回空结果/Idle，返回 `true`；其余任务返回 `false`。
pub(super) fn reply_web_translation(job: &Job, tx: &MsgSink) -> bool {
    match job {
        Job::TranslationLoad { request_id, key } => {
            let _ = tx.send(Msg::TranslationLoaded {
                request_id: *request_id,
                key: key.clone(),
                result: Ok(Vec::new()),
            });
        }
        Job::TranslationRun { request_id, request } => {
            let _ = tx.send(Msg::TranslationFinished {
                request_id: *request_id,
                key: request.key.clone(),
                result: Ok(TranslationRunSummary::default()),
            });
        }
        Job::TranslationSelection {
            request_id,
            clip_id,
            ..
        } => {
            let _ = tx.send(Msg::TranslationSelectionDone {
                request_id: *request_id,
                clip_id: clip_id.clone(),
                result: Err(crate::i18n::t("网页演示版暂不提供在线翻译").to_string()),
            });
        }
        Job::TranslationTest { request_id, .. } => {
            let _ = tx.send(Msg::TranslationTestDone {
                request_id: *request_id,
                result: Err(crate::i18n::t("网页演示版暂不提供在线翻译").to_string()),
            });
        }
        Job::TranslationTitles {
            request_id,
            target_lang,
            engine_key,
        } => {
            let _ = tx.send(Msg::TranslationTitlesLoaded {
                request_id: *request_id,
                target_lang: target_lang.clone(),
                engine_key: engine_key.clone(),
                titles: HashMap::new(),
            });
        }
        Job::TranslationCacheInfo { request_id } => {
            let _ = tx.send(Msg::TranslationCacheInfo {
                request_id: *request_id,
                result: Ok(0),
            });
        }
        Job::TranslationCacheClear { request_id } => {
            let _ = tx.send(Msg::TranslationCacheCleared {
                request_id: *request_id,
                result: Ok(0),
            });
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use fullfold_core::translate::TranslationKey;

    fn sink() -> (MsgSink, async_channel::Receiver<Msg>) {
        let (msg_tx, msg_rx) = async_channel::unbounded();
        let (wake_tx, _wake_rx) = async_channel::bounded(1);
        (MsgSink { msgs: msg_tx, wake: wake_tx }, msg_rx)
    }

    #[::core::prelude::v1::test]
    fn web_translation_jobs_reply_immediately_without_unavailable_notice() {
        let (tx, rx) = sink();
        let key = TranslationKey {
            clip_id: "c1".into(),
            content_hash: "h".into(),
            target_lang: "zh-CN".into(),
            engine_key: "free".into(),
        };
        assert!(reply_web_translation(
            &Job::TranslationLoad { request_id: 7, key: key.clone() },
            &tx
        ));
        match rx.try_recv().unwrap() {
            Msg::TranslationLoaded { request_id: 7, result: Ok(rows), .. } => assert!(rows.is_empty()),
            _ => panic!("expected empty TranslationLoaded"),
        }
        assert!(reply_web_translation(
            &Job::TranslationRun {
                request_id: 8,
                request: super::super::TranslationRunRequest {
                    key,
                    blocks: Vec::new(),
                    title: None,
                    visible_block_ids: Vec::new(),
                    batch_size: 4,
                    concurrency: 4,
                    force_refresh: false,
                    settings: Default::default(),
                    secrets: Default::default(),
                    cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    retry_block_id: None,
                },
            },
            &tx
        ));
        match rx.try_recv().unwrap() {
            Msg::TranslationFinished { request_id: 8, result: Ok(summary), .. } => {
                assert_eq!(summary.translations_count, 0);
            }
            _ => panic!("expected immediate empty TranslationFinished"),
        }
        assert!(reply_web_translation(
            &Job::TranslationTitles {
                request_id: 9,
                target_lang: "zh-CN".into(),
                engine_key: "free".into(),
            },
            &tx
        ));
        assert!(matches!(
            rx.try_recv().unwrap(),
            Msg::TranslationTitlesLoaded { request_id: 9, .. }
        ));
        assert!(!reply_web_translation(&Job::Rescan, &tx));
    }
}
