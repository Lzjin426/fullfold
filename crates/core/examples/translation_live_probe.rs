//! 真实网络验证脚本（不写入任何密钥/日志）：
//! - `cargo run --profile quick --locked -p fullfold-core --example translation_live_probe -- free`
//! - 设置 `DEEPSEEK_API_KEY` 后可运行 `deepseek` 模式；设置 `DEEPL_API_KEY` 后可运行 `deepl` 模式。
//!   密钥仅从环境变量读取，不打印、不落盘，错误输出统一经 `redact_text` 脱敏。
//! - 使用隔离的进程内缓存与设置，不接触真实图库、正式设置目录或凭据文件。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use fullfold_core::translate::engine::{HttpProvider, test_connection, EngineEndpoints};
use fullfold_core::translate::pipeline::{
    run_pipeline, PipelineRequest, TranslationCacheBackend,
};
use fullfold_core::translate::{
    content_hash, extract_blocks, redact_text, AiPreset, TranslationKey, TranslationRecord,
    TranslationSecrets, TranslationSettings,
};

struct MemCache(Mutex<HashMap<(String, String, String, String, String), TranslationRecord>>);

impl TranslationCacheBackend for MemCache {
    fn load_translations(&self, key: &TranslationKey) -> Result<HashMap<String, String>, String> {
        let guard = self.0.lock().map_err(|_| "cache lock poisoned".to_string())?;
        Ok(guard
            .iter()
            .filter(|((cid, ch, lang, eng, _), _)| {
                cid == &key.clip_id
                    && ch == &key.content_hash
                    && lang == &key.target_lang
                    && eng == &key.engine_key
            })
            .map(|((_, _, _, _, item), rec)| (item.clone(), rec.translated_text.clone()))
            .collect())
    }

    fn save_translations(
        &self,
        key: &TranslationKey,
        rows: &[TranslationRecord],
    ) -> Result<(), String> {
        let mut guard = self.0.lock().map_err(|_| "cache lock poisoned".to_string())?;
        for r in rows {
            let k = (
                key.clip_id.clone(),
                key.content_hash.clone(),
                key.target_lang.clone(),
                key.engine_key.clone(),
                r.item_id.clone(),
            );
            guard.insert(k, r.clone());
        }
        Ok(())
    }
}

fn sample_article() -> String {
    let paras = [
        "Modern web typography balances readability, rhythm, and restraint across very different screens.",
        "A good reading interface keeps the source intact while offering translations as a quiet companion layer.",
        "Bilingual layouts should never disturb the original paragraphs or move existing annotations.",
        "Viewport-first batching translates what a person is looking at before the rest of a long article.",
        "Each batch groups a handful of paragraphs so concurrency can stay useful without flooding a provider.",
        "Local caching makes reopening an article instant, even when the network is slow or unavailable.",
        "Short selections need contextual translation that fits naturally inside a small floating bubble.",
        "Code blocks, inline code, formulas, and pure links should be skipped and preserved exactly as written.",
        "A single failed batch should not discard successful paragraphs; retrying merges only the missing parts.",
        "Readers can switch between the original, bilingual, and translation-only views with no delay.",
        "Exports can optionally include cached translations without changing output when the option is off.",
        "Clear cache controls only remove derived translations and never touch source files or highlights.",
    ];
    let mut out = String::from("# Translation Pipeline Field Notes\n\n");
    for (i, p) in paras.iter().enumerate() {
        out.push_str(p);
        out.push_str("\n\n");
        if i == 4 {
            out.push_str("```rust\nfn keep_me() -> &'static str { \"原文代码块保持不变\" }\n```\n\n");
        }
    }
    out
}

fn run_engine(
    label: &str,
    settings: TranslationSettings,
    secrets: TranslationSecrets,
) -> Result<(), String> {
    let mut settings = settings;
    settings.normalize();
    let secret_values = secrets.all_values();
    let clean = |text: String| redact_text(&text, &secret_values);
    let endpoints = EngineEndpoints::default();
    let t0 = Instant::now();
    let conn = test_connection(&settings, &secrets, endpoints.clone())
        .map_err(|e| clean(format!("{label} test_connection failed: {e}")))?;
    println!("[{label}] test_connection ok in {:?}: {conn}", t0.elapsed());

    let provider = HttpProvider::new(settings.clone(), secrets);
    let md = sample_article();
    let blocks = extract_blocks(&md);
    let translatable = blocks.iter().filter(|b| b.translatable).count();
    let code_blocks = blocks
        .iter()
        .filter(|b| b.kind == fullfold_core::translate::BlockKind::CodeBlock)
        .count();
    if code_blocks == 0 || translatable == 0 {
        return Err(format!("{label}: extraction sanity failed (translatable={translatable}, code={code_blocks})"));
    }
    let visible_ids: Vec<String> = blocks
        .iter()
        .filter(|b| b.translatable)
        .take(3)
        .map(|b| b.id.clone())
        .collect();
    let key = TranslationKey {
        clip_id: "probe-clip".to_string(),
        content_hash: content_hash(&md),
        target_lang: settings.target_lang_code(),
        engine_key: settings.engine_key(),
    };
    let cache = MemCache(Mutex::new(HashMap::new()));
    let first_batch_at: Mutex<Option<Duration>> = Mutex::new(None);
    let start = Instant::now();
    let on_event = |ev: fullfold_core::translate::pipeline::BatchEvent| {
        if let Ok(mut g) = first_batch_at.lock() {
            if g.is_none() {
                *g = Some(start.elapsed());
            }
        }
        if let Some(err) = ev.error {
            eprintln!("[{label}] batch error (isolated): {}", clean(err));
        }
    };
    let req = PipelineRequest {
        key: key.clone(),
        blocks: blocks.clone(),
        title: Some("Translation Pipeline Field Notes".to_string()),
        visible_block_ids: visible_ids.clone(),
        batch_size: 4,
        concurrency: settings.concurrency(),
        force_refresh: false,
    };
    let outcome = run_pipeline(&req, &provider, &cache, &on_event)
        .map_err(|e| clean(format!("{label} pipeline failed: {e}")))?;
    let total = start.elapsed();
    let first = first_batch_at
        .lock()
        .ok()
        .and_then(|g| *g)
        .map(|d| format!("{d:?}"))
        .unwrap_or_else(|| "n/a".to_string());
    println!(
        "[{label}] pipeline: blocks={translatable} code_skipped={code_blocks} batched_outcome translations={} requests={} failed_batches={} first_batch={first} total={total:?}; visible={}",
        outcome.translations.len(),
        outcome.requests,
        outcome.failed_batches.len(),
        visible_ids.len()
    );
    if !outcome.failed_batches.is_empty() {
        println!("[{label}] warning: {} batch(es) failed", outcome.failed_batches.len());
    }

    // 第二次打开同一文章：本地缓存命中，0 请求。
    let cache_start = Instant::now();
    let second = run_pipeline(&req, &provider, &cache, &|_ev| {})
        .map_err(|e| clean(format!("{label} cached pipeline failed: {e}")))?;
    let cached_ms = cache_start.elapsed();
    println!(
        "[{label}] reopen cache: requests={} translations={} elapsed={cached_ms:?}",
        second.requests,
        second.translations.len()
    );
    if second.requests != 0 {
        return Err(format!("{label}: cache-hit expected 0 provider requests, got {}", second.requests));
    }

    // 划词轻译真实请求。
    let sel = provider
        .translate_selection(
            "Viewport-first batching translates what a person is looking at before the rest.",
            "Bilingual layouts keep source and translation together.",
        )
        .map_err(|e| clean(format!("{label} selection translate failed: {e}")))?;
    println!(
        "[{label}] selection target={} translation_len={} terms={}",
        sel.target_lang,
        sel.translation.chars().count(),
        sel.terms.len()
    );
    if sel.translation.trim().is_empty() {
        return Err(format!("{label}: empty selection translation"));
    }
    Ok(())
}

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "free".to_string());
    let entries: Vec<(&str, fn() -> Result<(), String>)> = vec![];
    let _ = entries;
    let mut failures = 0usize;
    if mode == "free" || mode == "all" {
        let settings = TranslationSettings::default();
        let secrets = TranslationSecrets::default();
        if let Err(err) = run_engine("free", settings, secrets) {
            eprintln!("FAIL {err}");
            failures += 1;
        }
    }
    if mode == "deepseek" || mode == "all" {
        let has_key = std::env::var("DEEPSEEK_API_KEY")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        if !has_key {
            println!("[deepseek] DEEPSEEK_API_KEY not set in environment; skipping real DeepSeek probe (no key value printed)");
        } else {
            let key = std::env::var("DEEPSEEK_API_KEY").unwrap_or_default();
            let mut settings = TranslationSettings::default();
            settings.engine = "ai".to_string();
            settings.ai_preset = AiPreset::DeepSeek.as_str().to_string();
            settings.ai_base_url = AiPreset::DeepSeek.default_base_url().to_string();
            settings.ai_model = AiPreset::DeepSeek.default_model().to_string();
            settings.ai_concurrency = 4;
            settings.normalize();
            let mut secrets = TranslationSecrets::default();
            secrets.set_ai_key(AiPreset::DeepSeek, &key);
            if let Err(err) = run_engine("deepseek", settings, secrets) {
                eprintln!("FAIL {err}");
                failures += 1;
            }
        }
    }
    if mode == "deepl" || mode == "all" {
        let has_key = std::env::var("DEEPL_API_KEY")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        if !has_key {
            println!("[deepl] DEEPL_API_KEY not set in environment; skipping real DeepL probe (no key value printed)");
        } else {
            let key = std::env::var("DEEPL_API_KEY").unwrap_or_default();
            let mut settings = TranslationSettings::default();
            settings.engine = "deepl".to_string();
            settings.deepl_plan = "free".to_string();
            settings.normalize();
            let mut secrets = TranslationSecrets::default();
            secrets.deepl_key = key;
            if let Err(err) = run_engine("deepl", settings, secrets) {
                eprintln!("FAIL {err}");
                failures += 1;
            }
        }
    }
    if failures > 0 {
        std::process::exit(1);
    }
    let _ = Duration::from_millis(0);
}
