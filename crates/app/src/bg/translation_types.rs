//! 翻译后台任务的请求/摘要纯数据类型（跨 wasm 编译，不含 I/O）。

use fullfold_core::translate::{
    ArticleBlock, TranslationKey, TranslationSecrets, TranslationSettings,
};

/// 全文翻译任务请求（后台线程执行；密钥仅驻留内存，绝不写日志）。
pub struct TranslationRunRequest {
    /// 缓存键：clip_id / content_hash / target_lang / engine_key。
    pub key: TranslationKey,
    /// 原文块。
    pub blocks: Vec<ArticleBlock>,
    /// 标题（可选，一并翻译并缓存）。
    pub title: Option<String>,
    /// 当前视口覆盖的块 ID（视口优先）。
    pub visible_block_ids: Vec<String>,
    /// 每批段落数（3..=5）。
    pub batch_size: usize,
    /// 并发路数（1..=8）。
    pub concurrency: usize,
    /// 重新翻译：忽略缓存并刷新。
    pub force_refresh: bool,
    /// 当前翻译设置。
    pub settings: TranslationSettings,
    /// 当前凭据（内存传递）。
    pub secrets: TranslationSecrets,
    /// 取消令牌：切文章/切库/清缓存/重新翻译时置位，管线每批前与写缓存前校验。
    pub cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 单块失败原地重试的目标块 ID（仅请求该块，不触碰其它失败块）。
    pub retry_block_id: Option<String>,
}

/// 全文翻译任务结束摘要。
#[derive(Clone, Debug, Default)]
pub struct TranslationRunSummary {
    /// 失败块 ID。
    pub failed_block_ids: Vec<String>,
    /// 失败批次 `(block_ids, error)`。
    pub failed_batches: Vec<(Vec<String>, String)>,
    /// 发出的批次请求数。
    pub requests: usize,
    /// 本次可用的译文总数。
    pub translations_count: usize,
    /// 标题译文。
    pub title_translation: Option<String>,
    /// 是否被取消（未完成批次不回写缓存）。
    pub cancelled: bool,
}
