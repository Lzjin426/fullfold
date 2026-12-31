//! 视口优先并发分批翻译管线：缓存命中优先、失败隔离、原地重试与事件回推。
//!
//! 引擎与存储都通过 trait 注入：真实桌面端使用 HTTP 引擎与 SQLite 缓存，
//! 单元测试使用可编程的 Mock 提供方与内存缓存，管线本身不被测试重写。

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use super::{
    protect_inline_markdown, record_matches_source, restore_inline_markdown_checked,
    split_text_chunks, text_hash, versioned_source_hash, ArticleBlock, TranslationBatch,
    TranslationKey, TranslationRecord, MAX_UNIT_CHARS, TITLE_BLOCK_ID,
};

/// 缓存行类型别名（与公开 `TranslationRecord` 同构）。
pub type TranslationCacheRow = TranslationRecord;

/// 翻译错误分类（展示与日志脱敏均基于此）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranslateError {
    /// 网络/超时/连接失败。
    Network(String),
    /// 非 2xx HTTP 响应。
    Http(u16, String),
    /// 鉴权失败（Key 缺失或无效）。
    Auth(String),
    /// 响应解析失败。
    Parse(String),
    /// 配置缺失（Base URL、Key、模型为空等）。
    Config(String),
}

impl std::fmt::Display for TranslateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TranslateError::Network(msg) => write!(f, "网络错误：{msg}"),
            TranslateError::Http(code, msg) => write!(f, "接口返回 {code}：{msg}"),
            TranslateError::Auth(msg) => write!(f, "鉴权失败：{msg}"),
            TranslateError::Parse(msg) => write!(f, "响应解析失败：{msg}"),
            TranslateError::Config(msg) => write!(f, "配置缺失：{msg}"),
        }
    }
}

impl std::error::Error for TranslateError {}

impl TranslateError {
    /// 是否为可重试的临时错误（网络/超时/5xx/429）。
    pub fn is_retryable(&self) -> bool {
        match self {
            TranslateError::Network(_) => true,
            TranslateError::Http(code, _) => *code == 429 || *code >= 500,
            _ => false,
        }
    }

    /// 是否表示单段网络超时（测试与提示文案用）。
    pub fn is_timeout(&self) -> bool {
        matches!(self, TranslateError::Network(msg) if msg.to_ascii_lowercase().contains("timeout") || msg.to_ascii_lowercase().contains("timed out") || msg.contains("超时"))
    }
}

/// 翻译提供方（一次请求翻译一批段落）。
pub trait TranslationProvider: Send + Sync {
    /// 批量翻译；返回数量必须与 `texts` 一致。
    fn translate_batch(&self, texts: &[String]) -> Result<Vec<String>, TranslateError>;

    /// 逐段翻译结果（用于按段隔离失败）。
    /// 默认整批同成败；免费机翻按段独立请求，可只让持续失败的段落报错。
    fn translate_batch_split(&self, texts: &[String]) -> Vec<Result<String, TranslateError>> {
        match self.translate_batch(texts) {
            Ok(out) if out.len() == texts.len() => out.into_iter().map(Ok).collect(),
            Ok(out) => {
                let err = TranslateError::Parse(format!(
                    "译文数量不匹配：期望 {}，实际 {}",
                    texts.len(),
                    out.len()
                ));
                (0..texts.len()).map(|_| Err(err.clone())).collect()
            }
            Err(err) => (0..texts.len()).map(|_| Err(err.clone())).collect(),
        }
    }
}

/// 翻译缓存后端（SQLite 或内存实现）。
pub trait TranslationCacheBackend: Send + Sync {
    /// 读取该键下已有译文（`item_id -> translated_text`）。
    fn load_translations(&self, key: &TranslationKey) -> Result<HashMap<String, String>, String>;
    /// 读取带 `source_hash` 的完整缓存行（供 schema/source 校验；默认由旧接口合成）。
    fn load_translation_records(
        &self,
        key: &TranslationKey,
    ) -> Result<Vec<TranslationRecord>, String> {
        self.load_translations(key).map(|map| {
            map.into_iter()
                .map(|(id, text)| TranslationRecord {
                    item_kind: if id == TITLE_BLOCK_ID {
                        "title"
                    } else {
                        "block"
                    }
                    .to_string(),
                    item_id: id,
                    source_hash: String::new(),
                    source_text: String::new(),
                    translated_text: text,
                })
                .collect()
        })
    }
    /// 写入若干缓存行（按主键 upsert）。
    fn save_translations(
        &self,
        key: &TranslationKey,
        rows: &[TranslationCacheRow],
    ) -> Result<(), String>;
}

/// 一批翻译完成（或失败）事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchEvent {
    /// 批内项 ID（含 `__title__`）。
    pub block_ids: Vec<String>,
    /// 成功时的译文（与 `block_ids` 等长）；失败为空。
    pub translations: Vec<String>,
    /// 失败原因；成功为 `None`。
    pub error: Option<String>,
}

/// 管线输入。
#[derive(Clone, Debug)]
pub struct PipelineRequest {
    /// 缓存键。
    pub key: TranslationKey,
    /// 原文块。
    pub blocks: Vec<ArticleBlock>,
    /// 文章标题（可选；有则一并翻译并缓存）。
    pub title: Option<String>,
    /// 当前视口覆盖的块 ID。
    pub visible_block_ids: Vec<String>,
    /// 每批段落数（3..=5，默认 4）。
    pub batch_size: usize,
    /// 并发路数（1..=8）。
    pub concurrency: usize,
    /// 重新翻译：忽略已有缓存并覆盖写入。
    pub force_refresh: bool,
}

/// 管线结果。
#[derive(Clone, Debug, Default)]
pub struct PipelineOutcome {
    /// 全部可用译文（缓存命中 + 本次成功）。
    pub translations: HashMap<String, String>,
    /// 标题译文。
    pub title_translation: Option<String>,
    /// 失败块 ID。
    pub failed_block_ids: Vec<String>,
    /// 失败批次详情 `(block_ids, error)`。
    pub failed_batches: Vec<(Vec<String>, String)>,
    /// 实际发出的批次请求数。
    pub requests: usize,
    /// 是否因取消令牌提前中止（未完成批次不写缓存）。
    pub cancelled: bool,
}

#[derive(Clone)]
struct PendingItem {
    /// 请求/批次内唯一 ID（分片时为 `unit#cN`）。
    id: String,
    /// 父翻译单元 ID（写缓存与回推事件使用）。
    parent_id: String,
    chunk_index: usize,
    chunk_total: usize,
    /// 本分片源文本（用于结构校验）。
    source_text: String,
    /// 父单元完整源文本（缓存哈希与 source_text）。
    parent_source: String,
    wire_text: String,
    saved: Vec<String>,
    is_title: bool,
    visible: bool,
}

fn cached_value_for(
    rows: &[TranslationRecord],
    id: &str,
    source_text: &str,
    is_title: bool,
) -> Option<String> {
    let kind = if is_title { "title" } else { "block" };
    rows.iter()
        .filter(|row| row.item_id == id && row.item_kind == kind)
        .find(|row| {
            !row.translated_text.trim().is_empty()
                && record_matches_source(&row.source_hash, source_text)
        })
        .map(|row| row.translated_text.clone())
}

fn pending_item_for_unit(
    unit: &super::TranslationUnit,
    visible: bool,
) -> Vec<PendingItem> {
    let chunks = split_text_chunks(&unit.source, MAX_UNIT_CHARS);
    let total = chunks.len();
    chunks
        .into_iter()
        .enumerate()
        .map(|(cix, chunk)| {
            let (wire, saved) = protect_inline_markdown(&chunk);
            PendingItem {
                id: if total == 1 {
                    unit.id.clone()
                } else {
                    format!("{}#c{}", unit.id, cix)
                },
                parent_id: unit.id.clone(),
                chunk_index: cix,
                chunk_total: total,
                source_text: chunk,
                parent_source: unit.source.clone(),
                wire_text: wire,
                saved,
                is_title: false,
                visible,
            }
        })
        .collect()
}

/// 执行一次翻译管线：读缓存 → 规划视口优先批次 → 有序并发请求 → 逐批落盘。
///
/// 单批失败不会中断其余批次；再次以 `force_refresh = false` 调用即只重试缺失块。
/// 每个批次完成即实时回调 `on_event`；覆盖视口的波次全部完成后再启动其余批次。
pub fn run_pipeline(
    request: &PipelineRequest,
    provider: &dyn TranslationProvider,
    cache: &dyn TranslationCacheBackend,
    on_event: &(dyn Fn(BatchEvent) + Send + Sync),
) -> Result<PipelineOutcome, String> {
    run_pipeline_cancellable(request, provider, cache, None, on_event)
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::SeqCst))
}

/// 带取消令牌的翻译管线：切文章/清缓存/重新翻译时可立即停止后续请求与缓存写入。
pub fn run_pipeline_cancellable(
    request: &PipelineRequest,
    provider: &dyn TranslationProvider,
    cache: &dyn TranslationCacheBackend,
    cancel: Option<&AtomicBool>,
    on_event: &(dyn Fn(BatchEvent) + Send + Sync),
) -> Result<PipelineOutcome, String> {
    let mut outcome = PipelineOutcome::default();
    if is_cancelled(cancel) {
        outcome.cancelled = true;
        return Ok(outcome);
    }
    let cached = if request.force_refresh {
        Vec::new()
    } else {
        cache
            .load_translation_records(&request.key)
            .unwrap_or_default()
    };
    let mut pending: Vec<PendingItem> = Vec::new();
    let visible_set: std::collections::HashSet<&str> = request
        .visible_block_ids
        .iter()
        .map(String::as_str)
        .collect();

    if let Some(title) = request.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        if let Some(hit) = cached_value_for(&cached, TITLE_BLOCK_ID, title, true) {
            outcome
                .translations
                .insert(TITLE_BLOCK_ID.to_string(), hit.clone());
            outcome.title_translation = Some(hit);
        } else {
            let (wire, saved) = protect_inline_markdown(title);
            pending.push(PendingItem {
                id: TITLE_BLOCK_ID.to_string(),
                parent_id: TITLE_BLOCK_ID.to_string(),
                chunk_index: 0,
                chunk_total: 1,
                source_text: title.to_string(),
                parent_source: title.to_string(),
                wire_text: wire,
                saved,
                is_title: true,
                visible: false,
            });
        }
    }

    for block in &request.blocks {
        for unit in &block.units {
            if !unit.translatable {
                continue;
            }
            if let Some(hit) = cached_value_for(&cached, &unit.id, &unit.source, false) {
                outcome.translations.insert(unit.id.clone(), hit);
                continue;
            }
            let visible = visible_set.contains(unit.id.as_str())
                || visible_set.contains(unit.block_id.as_str());
            pending.extend(pending_item_for_unit(unit, visible));
        }
    }

    if pending.is_empty() {
        return Ok(outcome);
    }

    // 3–5 段一组；覆盖视口的批次排最前。
    let batch_size = request.batch_size.clamp(3, 5);
    let mut batches: Vec<TranslationBatch> = Vec::new();
    // 除条数上限外还限制单请求总字符，避免超长分片/表格一次塞爆 GET URL 或 AI 输出。
    const MAX_BATCH_CHARS: usize = 1800;
    let mut cur: Vec<&PendingItem> = Vec::new();
    let mut cur_chars = 0usize;
    let flush = |chunk: &mut Vec<&PendingItem>, batches: &mut Vec<TranslationBatch>| {
        if chunk.is_empty() {
            return;
        }
        let visible = chunk.iter().any(|item| item.visible);
        let block_ids = chunk.iter().map(|item| item.id.clone()).collect();
        let texts = chunk.iter().map(|item| item.wire_text.clone()).collect();
        batches.push(TranslationBatch {
            order: 0,
            block_ids,
            texts,
            visible,
        });
        chunk.clear();
    };
    for item in &pending {
        let len = item.wire_text.chars().count();
        if !cur.is_empty()
            && (cur.len() >= batch_size || cur_chars + len > MAX_BATCH_CHARS)
        {
            flush(&mut cur, &mut batches);
            cur_chars = 0;
        }
        cur.push(item);
        cur_chars += len;
    }
    flush(&mut cur, &mut batches);
    let mut ordered: Vec<TranslationBatch> = Vec::new();
    ordered.extend(batches.iter().filter(|b| b.visible).cloned());
    ordered.extend(batches.iter().filter(|b| !b.visible).cloned());
    for (ix, batch) in ordered.iter_mut().enumerate() {
        batch.order = ix;
    }
    let item_by_id: HashMap<&str, &PendingItem> = pending
        .iter()
        .map(|item| (item.id.as_str(), item))
        .collect();
    outcome.requests = ordered.len();
    let concurrency = request.concurrency.clamp(1, 8).max(1);

    // 分两波：先并发请求覆盖视口的批次并实时推送事件，全部完成后再启动其余批次。
    let visible_batches: Vec<&TranslationBatch> =
        ordered.iter().filter(|b| b.visible).collect();
    let rest_batches: Vec<&TranslationBatch> =
        ordered.iter().filter(|b| !b.visible).collect();
    let mut chunk_progress: HashMap<String, Vec<Option<String>>> = HashMap::new();
    let mut failed_parents_seen: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    for wave in [&visible_batches, &rest_batches] {
        if wave.is_empty() {
            continue;
        }
        if is_cancelled(cancel) {
            outcome.cancelled = true;
            break;
        }
        let mut cancelled_in_wave = false;
        run_wave(wave, concurrency, provider, cancel, |order, result| {
            if cancelled_in_wave || is_cancelled(cancel) {
                cancelled_in_wave = true;
                return;
            }
            let Some(batch) = ordered.get(order) else {
                return;
            };
            let mut rows: Vec<TranslationCacheRow> = Vec::new();
            let mut ok_ids: Vec<String> = Vec::new();
            let mut ok_translations: Vec<String> = Vec::new();
            let mut fail_ids: Vec<String> = Vec::new();
            let mut fail_error: Option<String> = None;
            // 本批先累积各分片结果，父单元全部分片到位才落盘/回推。
            let mut completed_parents: Vec<String> = Vec::new();
            for (item_id, result) in batch.block_ids.iter().zip(result.into_iter()) {
                let Some(item) = item_by_id.get(item_id.as_str()) else {
                    continue;
                };
                match result {
                    Ok(text) => {
                        let restored = restore_inline_markdown_checked(
                            &item.source_text,
                            text.trim(),
                            &item.saved,
                        );
                        let progress = chunk_progress
                            .entry(item.parent_id.clone())
                            .or_insert_with(|| vec![None; item.chunk_total]);
                        if progress.len() < item.chunk_total {
                            progress.resize(item.chunk_total, None);
                        }
                        progress[item.chunk_index] = Some(restored);
                        if progress.iter().all(Option::is_some) {
                            let joined = progress
                                .iter()
                                .flatten()
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                                .join(" ");
                            chunk_progress.remove(&item.parent_id);
                            if completed_parents.contains(&item.parent_id) {
                                continue;
                            }
                            completed_parents.push(item.parent_id.clone());
                            outcome
                                .translations
                                .insert(item.parent_id.clone(), joined.clone());
                            if item.is_title {
                                outcome.title_translation = Some(joined.clone());
                            }
                            rows.push(TranslationCacheRow {
                                item_kind: if item.is_title { "title" } else { "block" }
                                    .to_string(),
                                item_id: item.parent_id.clone(),
                                source_hash: versioned_source_hash(&item.parent_source),
                                source_text: item.parent_source.clone(),
                                translated_text: joined.clone(),
                            });
                            ok_ids.push(item.parent_id.clone());
                            ok_translations.push(joined);
                        }
                    }
                    Err(err) => {
                        if failed_parents_seen.insert(item.parent_id.clone()) {
                            fail_ids.push(item.parent_id.clone());
                            if fail_error.is_none() {
                                fail_error = Some(err.to_string());
                            }
                        }
                    }
                }
            }
            if !rows.is_empty() {
                // 写缓存前再次校验取消：清缓存/切文章/新任务已启动时绝不回写旧结果。
                if is_cancelled(cancel) {
                    cancelled_in_wave = true;
                    return;
                }
                if let Err(err) = cache.save_translations(&request.key, &rows) {
                    on_event(BatchEvent {
                        block_ids: ok_ids.clone(),
                        translations: ok_translations.clone(),
                        error: Some(format!("写入缓存失败：{err}")),
                    });
                } else {
                    on_event(BatchEvent {
                        block_ids: ok_ids,
                        translations: ok_translations,
                        error: None,
                    });
                }
            }
            if !fail_ids.is_empty() {
                let err = fail_error.unwrap_or_else(|| "翻译失败".to_string());
                outcome
                    .failed_batches
                    .push((fail_ids.clone(), err.clone()));
                outcome
                    .failed_block_ids
                    .extend(fail_ids.iter().cloned());
                on_event(BatchEvent {
                    block_ids: fail_ids,
                    translations: Vec::new(),
                    error: Some(err),
                });
            }
        });
        if cancelled_in_wave || is_cancelled(cancel) {
            outcome.cancelled = true;
            break;
        }
    }
    Ok(outcome)
}

/// 一波批次在并发上限内执行：每个批次完成立刻通过通道送回主线程处理并回调，
/// 不再等整波结束才统一派发。取消后停止领取新批，已在飞结果被丢弃。
fn run_wave(
    wave: &[&TranslationBatch],
    concurrency: usize,
    provider: &dyn TranslationProvider,
    cancel: Option<&AtomicBool>,
    mut on_result: impl FnMut(usize, Vec<Result<String, TranslateError>>),
) {
    if wave.is_empty() {
        return;
    }
    let workers = concurrency.clamp(1, 8).min(wave.len()).max(1);
    let queue: Mutex<VecDeque<usize>> = Mutex::new((0..wave.len()).collect());
    let (tx, rx) = std::sync::mpsc::channel::<(usize, Vec<Result<String, TranslateError>>)>();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let queue = &queue;
            let tx = tx.clone();
            scope.spawn(move || loop {
                if is_cancelled(cancel) {
                    break;
                }
                let wave_ix = {
                    let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
                    match q.pop_front() {
                        Some(ix) => ix,
                        None => break,
                    }
                };
                if is_cancelled(cancel) {
                    break;
                }
                let batch = wave[wave_ix];
                let results = provider.translate_batch_split(&batch.texts);
                let results = if results.len() == batch.texts.len() {
                    results
                } else {
                    let err = TranslateError::Parse(format!(
                        "译文数量不匹配：期望 {}，实际 {}",
                        batch.texts.len(),
                        results.len()
                    ));
                    (0..batch.texts.len()).map(|_| Err(err.clone())).collect()
                };
                let _ = tx.send((batch.order, results));
            });
        }
        drop(tx);
        for (order, results) in rx {
            if is_cancelled(cancel) {
                continue;
            }
            on_result(order, results);
        }
    });
}

/// 把单个块（或标题）文本拼成稳定哈希（缓存行用）。
pub fn block_source_hash(text: &str) -> String {
    text_hash(text)
}

impl TranslationCacheBackend for crate::Fullfold {
    fn load_translations(
        &self,
        key: &TranslationKey,
    ) -> Result<HashMap<String, String>, String> {
        use crate::api::Backend;
        self.translation_load(key)
            .map(|rows| {
                rows.into_iter()
                    .map(|row| (row.item_id, row.translated_text))
                    .collect()
            })
            .map_err(|e| e.to_string())
    }

    fn load_translation_records(
        &self,
        key: &TranslationKey,
    ) -> Result<Vec<TranslationRecord>, String> {
        use crate::api::Backend;
        self.translation_load(key).map_err(|e| e.to_string())
    }

    fn save_translations(
        &self,
        key: &TranslationKey,
        rows: &[TranslationCacheRow],
    ) -> Result<(), String> {
        use crate::api::Backend;
        self.translation_save(key, rows).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use crate::translate::{content_hash, extract_blocks, visible_block_ids_for_range};

    struct MockProvider {
        calls: Mutex<Vec<Vec<String>>>,
        fail_marker: Option<String>,
        delay_ms: u64,
        translated_prefix: String,
    }

    impl MockProvider {
        fn new(fail_marker: Option<&str>, delay_ms: u64) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                fail_marker: fail_marker.map(str::to_string),
                delay_ms,
                translated_prefix: "译:".to_string(),
            }
        }
        fn calls(&self) -> Vec<Vec<String>> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl TranslationProvider for MockProvider {
        fn translate_batch(&self, texts: &[String]) -> Result<Vec<String>, TranslateError> {
            {
                let mut calls = self.calls.lock().unwrap();
                calls.push(texts.to_vec());
            }
            if self.delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(self.delay_ms));
            }
            if self
                .fail_marker
                .as_deref()
                .is_some_and(|marker| texts.iter().any(|t| t.contains(marker)))
            {
                return Err(TranslateError::Network("request timeout".to_string()));
            }
            Ok(texts
                .iter()
                .map(|t| format!("{}{}", self.translated_prefix, t))
                .collect())
        }
    }

    #[derive(Default)]
    struct MemCache {
        rows: Mutex<HashMap<String, HashMap<String, String>>>,
        saves: AtomicUsize,
    }

    fn cache_key(key: &TranslationKey) -> String {
        format!(
            "{}|{}|{}|{}",
            key.clip_id, key.content_hash, key.target_lang, key.engine_key
        )
    }

    impl TranslationCacheBackend for MemCache {
        fn load_translations(
            &self,
            key: &TranslationKey,
        ) -> Result<HashMap<String, String>, String> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .get(&cache_key(key))
                .cloned()
                .unwrap_or_default())
        }

        fn save_translations(
            &self,
            key: &TranslationKey,
            rows: &[TranslationCacheRow],
        ) -> Result<(), String> {
            self.saves.fetch_add(1, Ordering::SeqCst);
            let mut guard = self.rows.lock().unwrap();
            let entry = guard.entry(cache_key(key)).or_default();
            for row in rows {
                entry.insert(row.item_id.clone(), row.translated_text.clone());
            }
            Ok(())
        }
    }

    fn article_markdown() -> String {
        let mut md = String::new();
        for i in 1..=12 {
            md.push_str(&format!("Paragraph number {i} has enough English text.\n\n"));
            if i == 3 || i == 9 {
                md.push_str("```\nlet secret_code = true;\n```\n\n");
            }
        }
        md.push_str("> Quoted line one worth translating.\n");
        md
    }

    fn base_request(md: &str, visible: Vec<String>) -> PipelineRequest {
        let blocks = extract_blocks(md);
        PipelineRequest {
            key: TranslationKey {
                clip_id: "clip_1".into(),
                content_hash: content_hash(md),
                target_lang: "zh-CN".into(),
                engine_key: "free".into(),
            },
            blocks,
            title: None,
            visible_block_ids: visible,
            batch_size: 4,
            concurrency: 4,
            force_refresh: false,
        }
    }

    #[test]
    fn viewport_first_batches_and_code_blocks_never_requested() {
        let md = article_markdown();
        let blocks = extract_blocks(&md);
        let visible = visible_block_ids_for_range(&blocks, 4..5);
        let req = base_request(&md, visible);
        let provider = MockProvider::new(None, 10);
        let cache = MemCache::default();
        let events = Mutex::new(Vec::new());
        let outcome = run_pipeline(&req, &provider, &cache, &|ev| {
            events.lock().unwrap().push(ev);
        })
        .unwrap();
        assert!(outcome.failed_block_ids.is_empty());
        let calls = provider.calls();
        assert!(!calls.is_empty());
        assert!(calls[0].iter().any(|t| t.contains("number 5")), "first request must cover visible paragraph: {:?}", calls[0]);
        let all: String = calls.iter().flatten().cloned().collect::<Vec<_>>().join("\n");
        assert!(!all.contains("secret_code"), "code block must never be requested");
        assert!(all.contains("Quoted line one"));
        // 12 paragraphs + 1 quote = 13 items → 4 batches (4+4+4+1).
        assert_eq!(calls.len(), 4);
    }

    #[test]
    fn cache_hit_makes_zero_provider_calls_and_refresh_requests_again() {
        let md = article_markdown();
        let req = base_request(&md, Vec::new());
        let provider = MockProvider::new(None, 0);
        let cache = MemCache::default();
        run_pipeline(&req, &provider, &cache, &|_| {}).unwrap();
        let first_calls = provider.calls().len();
        assert_eq!(first_calls, 4);
        let provider2 = MockProvider::new(None, 0);
        let outcome = run_pipeline(&req, &provider2, &cache, &|_| {}).unwrap();
        assert_eq!(provider2.calls().len(), 0, "second open must be 100% cache hit");
        assert_eq!(outcome.translations.len(), 13);
        let mut refresh = req.clone();
        refresh.force_refresh = true;
        let provider3 = MockProvider::new(None, 0);
        run_pipeline(&refresh, &provider3, &cache, &|_| {}).unwrap();
        assert_eq!(provider3.calls().len(), 4, "force refresh must request again");
        assert!(cache.saves.load(Ordering::SeqCst) >= 8);
    }

    #[test]
    fn single_batch_failure_isolated_and_retry_merges_into_cache() {
        let md = article_markdown();
        let req = base_request(&md, Vec::new());
        let provider = MockProvider::new(Some("number 5"), 20);
        let cache = MemCache::default();
        let events = Arc::new(Mutex::new(Vec::new()));
        let events_cb = events.clone();
        let outcome = run_pipeline(&req, &provider, &cache, &move |ev| {
            events_cb.lock().unwrap().push(ev);
        })
        .unwrap();
        assert_eq!(outcome.failed_batches.len(), 1);
        let failed = outcome.failed_batches[0].0.clone();
        assert_eq!(failed.len(), 4);
        assert_eq!(outcome.translations.len(), 9, "other 3 batches must land");
        let cached = cache.load_translations(&req.key).unwrap();
        assert_eq!(cached.len(), 9);
        // Retry: only failed batch is requested.
        let provider_retry = MockProvider::new(None, 0);
        let retry_outcome = run_pipeline(&req, &provider_retry, &cache, &|_| {}).unwrap();
        assert!(retry_outcome.failed_batches.is_empty());
        assert_eq!(provider_retry.calls().len(), 1);
        assert_eq!(provider_retry.calls()[0].len(), 4);
        let cached = cache.load_translations(&req.key).unwrap();
        assert_eq!(cached.len(), 13);
        assert_eq!(retry_outcome.translations.len(), 13);
    }
}
