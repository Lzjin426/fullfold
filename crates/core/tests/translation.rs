//! 剪藏阅读器翻译：5 条必红硬考卷的 core 侧回归（旧实现无此能力，全部先红后绿）。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fullfold_core::{
    ArticleDoc, Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, ItemId,
};
use fullfold_core::config::settings::AppSettings;
use fullfold_core::translate::engine::{
    test_connection, EngineEndpoints, HttpProvider,
};
use fullfold_core::translate::pipeline::{
    run_pipeline, PipelineRequest, TranslateError, TranslationCacheBackend, TranslationProvider,
};
use fullfold_core::translate::{
    append_bilingual_markdown, content_hash, extract_blocks, plan_batches, visible_block_ids_for_range,
    AiPreset, ArticleBlock, SelectionTranslation, TranslationKey, TranslationMode, TranslationRecord,
    TranslationSecrets, TranslationSettings, TARGET_LANGUAGES,
};
use fullfold_core::Fullfold;

/// 真实目标译文映射（改写词语并保留 Markdown/占位符，不是原文加前缀）。
fn mock_translate(text: &str) -> String {
    const PHRASES: &[(&str, &str)] = &[
        (
            "A Practical Guide to Local-First Reading",
            "本地优先阅读实用指南",
        ),
        (
            "Paragraph number",
            "段落编号",
        ),
        (
            "explains how local-first reading keeps highlights anchored to the original text.",
            "说明本地优先阅读如何把高亮锚定在原文上。",
        ),
        (
            "Quoted sentence that should also be translated in place.",
            "引用句子也应就地翻译。",
        ),
        (
            "Retry Article",
            "重试文章",
        ),
    ];
    let mut out = text.to_string();
    for (src, dst) in PHRASES {
        out = out.replace(src, dst);
    }
    // 若夹具后续新增英文词，逐词改写为可辨中文，绝不原样回显。
    let mut result = String::with_capacity(out.len());
    let mut chars = out.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch as u32 == 0xE000 {
            result.push(ch);
            for tok in chars.by_ref() {
                result.push(tok);
                if tok as u32 == 0xE001 {
                    break;
                }
            }
            continue;
        }
        if ch.is_ascii_alphabetic() {
            let mut word = String::from(ch);
            while let Some(&next) = chars.peek() {
                if next.is_ascii_alphanumeric() || next == '_' {
                    word.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            result.push_str("译文");
            result.push_str(&word);
        } else {
            result.push(ch);
        }
    }
    result
}

fn article_markdown() -> String {
    let mut md = String::new();
    md.push_str("# A Practical Guide to Local-First Reading\n\n");
    for i in 1..=12 {
        md.push_str(&format!(
            "Paragraph number {i} explains how local-first reading keeps highlights anchored to the original text.\n\n"
        ));
        if i == 3 || i == 9 {
            md.push_str(&format!(
                "```rust\nfn code_block_{i}() -> bool {{ true }}\n```\n\n"
            ));
        }
    }
    md.push_str("> Quoted sentence that should also be translated in place.\n");
    md
}

fn save_article(lib: &Fullfold, md: &str, title: &str) -> ItemId {
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/articles/local-first".into(),
            title: title.into(),
            site: "example.com".into(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: md.into(),
            html: "<html><body><p>snapshot</p></body></html>".into(),
            text: String::new(),
            reading_min: 4,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };
    let mut progress = |_| {};
    let report = lib.save_capture(&payload, &mut progress).unwrap();
    report.items.into_iter().next().expect("captured article id")
}

fn temp_lib() -> (tempfile::TempDir, Fullfold) {
    let dir = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(dir.path()).unwrap();
    (dir, lib)
}

struct RecordingProvider {
    calls: Mutex<Vec<Vec<String>>>,
    fail_marker: Option<&'static str>,
    delay_ms: u64,
}

impl RecordingProvider {
    fn new(fail_marker: Option<&'static str>, delay_ms: u64) -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            fail_marker,
            delay_ms,
        }
    }
    fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
    fn calls(&self) -> Vec<Vec<String>> {
        self.calls.lock().unwrap().clone()
    }
}

impl TranslationProvider for RecordingProvider {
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
            .is_some_and(|marker| texts.iter().any(|t| t.contains(marker)))
        {
            return Err(TranslateError::Network("request timeout".into()));
        }
        Ok(texts.iter().map(|t| mock_translate(t)).collect())
    }
}

fn base_key(md: &str) -> TranslationKey {
    TranslationKey {
        clip_id: "clip_test".into(),
        content_hash: content_hash(md),
        target_lang: "zh-CN".into(),
        engine_key: "free".into(),
    }
}

fn base_request(md: &str, blocks: Vec<ArticleBlock>, visible: Vec<String>) -> PipelineRequest {
    PipelineRequest {
        key: base_key(md),
        blocks,
        title: Some("A Practical Guide to Local-First Reading".into()),
        visible_block_ids: visible,
        batch_size: 4,
        concurrency: 4,
        force_refresh: false,
    }
}

// 考卷 1：视口优先分批 + 代码块跳过。
#[test]
fn exam1_viewport_first_batches_and_code_blocks_skipped() {
    let md = article_markdown();
    let blocks = extract_blocks(&md);
    let code_blocks: Vec<&ArticleBlock> = blocks
        .iter()
        .filter(|b| b.kind == fullfold_core::translate::BlockKind::CodeBlock)
        .collect();
    assert_eq!(code_blocks.len(), 2);
    assert!(code_blocks.iter().all(|b| !b.translatable));

    // 第 5 个正文段落（标题占 index 0）在视口内。
    let visible = visible_block_ids_for_range(&blocks, 5..6);
    let planned = plan_batches(&blocks, &visible, 4);
    assert!(planned[0].visible);
    assert!(planned[0].texts.iter().any(|t| t.contains("number 5")));
    let planned_text: String = planned
        .iter()
        .flat_map(|b| b.texts.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!planned_text.contains("code_block_3"));
    assert!(!planned_text.contains("code_block_9"));

    let req = base_request(&md, blocks.clone(), visible);
    let provider = RecordingProvider::new(None, 10);
    let cache = InMemoryCache::default();
    let outcome = run_pipeline(&req, &provider, &cache, &|_| {}).unwrap();
    assert!(outcome.failed_batches.is_empty());
    let calls = provider.calls();
    assert!(calls[0].iter().any(|t| t.contains("number 5")), "first request must be viewport batch");
    let all_requested: String = calls.iter().flatten().cloned().collect::<Vec<_>>().join("\n");
    assert!(!all_requested.contains("code_block_"), "code blocks never enter requests");
    assert!(all_requested.contains("Quoted sentence"));

    // 输出原样保留代码块。
    let out = append_bilingual_markdown(&md, &blocks, &outcome.translations, TranslationMode::Bilingual);
    assert!(out.contains("```rust\nfn code_block_3() -> bool { true }\n```"));
    assert!(out.contains("```rust\nfn code_block_9() -> bool { true }\n```"));
    assert!(out.contains("段落编号 5"));
    assert!(!out.contains("【译】"));
}

#[derive(Default)]
struct InMemoryCache {
    rows: Mutex<HashMap<String, HashMap<String, String>>>,
}

impl TranslationCacheBackend for InMemoryCache {
    fn load_translations(
        &self,
        key: &TranslationKey,
    ) -> Result<HashMap<String, String>, String> {
        let k = format!(
            "{}|{}|{}|{}",
            key.clip_id, key.content_hash, key.target_lang, key.engine_key
        );
        Ok(self.rows.lock().unwrap().get(&k).cloned().unwrap_or_default())
    }

    fn save_translations(
        &self,
        key: &TranslationKey,
        rows: &[TranslationRecord],
    ) -> Result<(), String> {
        let k = format!(
            "{}|{}|{}|{}",
            key.clip_id, key.content_hash, key.target_lang, key.engine_key
        );
        let mut guard = self.rows.lock().unwrap();
        let entry = guard.entry(k).or_default();
        for row in rows {
            entry.insert(row.item_id.clone(), row.translated_text.clone());
        }
        Ok(())
    }
}

// 考卷 2：本地缓存命中与不脏原文（真实 SQLite 图库）。
#[test]
fn exam2_cache_hit_and_source_never_mutated() {
    let md = article_markdown();
    let (_dir, lib) = temp_lib();
    let id = save_article(&lib, &md, "A Practical Guide to Local-First Reading");
    let doc: ArticleDoc = lib.article(&id).unwrap();
    let before_bytes = std::fs::read(&doc.markdown_path).unwrap();
    let before_hash = content_hash(&md);

    let blocks = extract_blocks(&md);
    let req = PipelineRequest {
        key: TranslationKey {
            clip_id: id.clone(),
            content_hash: before_hash.clone(),
            target_lang: "zh-CN".into(),
            engine_key: "free".into(),
        },
        blocks: blocks.clone(),
        title: Some("A Practical Guide to Local-First Reading".into()),
        visible_block_ids: visible_block_ids_for_range(&blocks, 0..2),
        batch_size: 4,
        concurrency: 4,
        force_refresh: false,
    };
    let provider = RecordingProvider::new(None, 0);
    run_pipeline(&req, &provider, &lib, &|_| {}).unwrap();
    assert!(provider.call_count() > 0);

    // 原文与 content_hash 字节级不变。
    let after_bytes = std::fs::read(&doc.markdown_path).unwrap();
    assert_eq!(before_bytes, after_bytes);
    assert_eq!(before_hash, content_hash(&String::from_utf8(after_bytes.clone()).unwrap()));

    // 第二次打开：0 次 provider 调用（100% 缓存命中）。
    let provider2 = RecordingProvider::new(None, 0);
    let outcome2 = run_pipeline(&req, &provider2, &lib, &|_| {}).unwrap();
    assert_eq!(provider2.call_count(), 0, "second open must be 100% cache hit");
    assert!(outcome2.translations.len() >= 14);
    assert_eq!(outcome2.title_translation.as_deref(), Some("本地优先阅读实用指南"));

    // 译题持久化：剪藏列表可读取。
    let titles = lib.translation_titles("zh-CN", "free").unwrap();
    assert!(titles.get(&id).unwrap().contains("本地优先阅读实用指南"));

    // 仅「重新翻译」再次请求并刷新缓存。
    let mut refresh = req.clone();
    refresh.force_refresh = true;
    let provider3 = RecordingProvider::new(None, 0);
    run_pipeline(&refresh, &provider3, &lib, &|_| {}).unwrap();
    assert!(provider3.call_count() > 0);
    let cached_rows = lib
        .translation_load(&req.key)
        .unwrap();
    assert!(!cached_rows.is_empty());

    // 导出双语：开启时带出译文，未开启时原文逐字节不变。
    let plain = lib.article_markdown_for_export(&id, false, "zh-CN").unwrap().unwrap();
    assert_eq!(plain, md);
    let bilingual = lib
        .export_quiet_markdown_bilingual(&id, false, "zh-CN")
        .unwrap();
    assert!(bilingual.markdown.contains("段落编号 1"));
    assert!(bilingual.markdown.contains("Paragraph number 1"));
    assert!(!bilingual.markdown.contains("【译】"));
    let quiet_xml = lib.export_quiet_bilingual(&id, "zh-CN").unwrap();
    assert!(quiet_xml.xml.contains("段落编号"));

    // 缓存占用与清理只清译文表，不动条目与原文。
    let usage = lib.translation_cache_usage().unwrap();
    assert!(usage > 0);
    let freed = lib.translation_cache_clear().unwrap();
    assert!(freed > 0);
    assert_eq!(lib.translation_cache_usage().unwrap(), 0);
    assert_eq!(std::fs::read(&doc.markdown_path).unwrap(), before_bytes);
    let provider4 = RecordingProvider::new(None, 0);
    run_pipeline(&req, &provider4, &lib, &|_| {}).unwrap();
    assert!(provider4.call_count() > 0, "cache cleared must translate again");
}

// 考卷 3：单段失败原地重试不丢其余段（真实 SQLite 缓存 + 4 路并发）。
#[test]
fn exam3_single_batch_failure_isolated_and_retry_merges() {
    let md = article_markdown();
    let (_dir, lib) = temp_lib();
    let id = save_article(&lib, &md, "Retry Article");
    let blocks = extract_blocks(&md);
    let req = PipelineRequest {
        key: TranslationKey {
            clip_id: id.clone(),
            content_hash: content_hash(&md),
            target_lang: "zh-CN".into(),
            engine_key: "free".into(),
        },
        blocks: blocks.clone(),
        title: None,
        visible_block_ids: Vec::new(),
        batch_size: 4,
        concurrency: 4,
        force_refresh: false,
    };
    let events = Arc::new(Mutex::new(Vec::new()));
    let events_cb = events.clone();
    let provider = RecordingProvider::new(Some("number 5"), 15);
    let outcome = run_pipeline(&req, &provider, &lib, &move |ev| {
        events_cb.lock().unwrap().push(ev);
    })
    .unwrap();
    assert_eq!(outcome.failed_batches.len(), 1, "exactly the 2nd batch fails");
    assert_eq!(outcome.translations.len(), 10, "other 3 batches must persist");
    let failed_ids = outcome.failed_batches[0].0.clone();
    assert_eq!(failed_ids.len(), 4);
    let cached = lib.translation_load(&req.key).unwrap();
    assert_eq!(cached.len(), 10);

    // 原地重试：只请求失败段，成功后完整合入缓存。
    let retry_provider = RecordingProvider::new(None, 0);
    let retry_outcome = run_pipeline(&req, &retry_provider, &lib, &|_| {}).unwrap();
    assert!(retry_outcome.failed_batches.is_empty());
    assert_eq!(retry_provider.call_count(), 1);
    assert_eq!(retry_provider.calls()[0].len(), 4);
    assert_eq!(retry_outcome.translations.len(), 14);
    let cached = lib.translation_load(&req.key).unwrap();
    assert_eq!(cached.len(), 14);
    assert!(failed_ids.iter().all(|id| retry_outcome.translations.contains_key(id)));
}

// 考卷 5：三档引擎配置与 Key 防泄漏。
#[test]
fn exam5_presets_defaults_and_secret_redaction() {
    let expected = [
        (AiPreset::DeepSeek, "https://api.deepseek.com/v1", "deepseek-chat"),
        (AiPreset::OpenAi, "https://api.openai.com/v1", "gpt-4.1-mini"),
        (
            AiPreset::Gemini,
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "gemini-2.0-flash",
        ),
        (
            AiPreset::SiliconFlow,
            "https://api.siliconflow.cn/v1",
            "Qwen/Qwen2.5-7B-Instruct",
        ),
        (
            AiPreset::OpenRouter,
            "https://openrouter.ai/api/v1",
            "openai/gpt-4.1-mini",
        ),
        (AiPreset::Ollama, "http://127.0.0.1:11434/v1", "qwen2.5:7b"),
        (AiPreset::Custom, "", ""),
    ];
    assert_eq!(AiPreset::ALL.len(), 7);
    for (preset, base, model) in expected {
        let mut s = TranslationSettings::default();
        s.engine = "ai".into();
        s.ai_preset = preset.as_str().into();
        s.ai_base_url = preset.default_base_url().into();
        s.ai_model = preset.default_model().into();
        s.normalize();
        assert_eq!(s.ai_base_url, base, "{:?}", preset);
        assert_eq!(s.ai_model, model, "{:?}", preset);
        if preset != AiPreset::Custom {
            assert!(!s.ai_model.to_ascii_lowercase().contains("reasoner"));
            assert!(!s.ai_model.to_ascii_lowercase().contains("thinking"));
        }
    }
    assert!(!AiPreset::Ollama.needs_api_key());
    let mut secrets = TranslationSecrets::default();
    secrets.deepl_key = "deepl-fake-key-for-test".into();
    secrets.set_ai_key(AiPreset::DeepSeek, "test-secret-key-value-xyz");
    let mut settings = AppSettings::default();
    settings.translation.engine = "ai".into();
    settings.translation.ai_preset = "ollama".into();
    assert!(secrets.is_configured(&settings.translation), "Ollama must not require key");
    settings.translation.ai_preset = "deepseek".into();
    assert!(secrets.is_configured(&settings.translation));

    // 序列化 settings.json 本身绝不含密钥；诊断输出绝不出现明文 Key。
    let settings_json = serde_json::to_string(&settings).unwrap();
    assert!(!settings_json.contains("deepl-fake-key-for-test"));
    assert!(!settings_json.contains("test-secret-key-value-xyz"));
    let diagnostic = settings.diagnostic_json(&secrets);
    assert!(!diagnostic.contains("deepl-fake-key-for-test"));
    assert!(!diagnostic.contains("test-secret-key-value-xyz"));
    let debug = format!("{secrets:?}");
    assert!(!debug.contains("deepl-fake-key-for-test"));
    assert!(!debug.contains("test-secret-key-value-xyz"));
    let redacted = fullfold_core::translate::redact_text(
        &format!(
            "Bearer token-should-hide-123456 deepl-fake-key-for-test test-secret-key-value-xyz"
        ),
        &secrets.all_values(),
    );
    assert!(!redacted.contains("token-should-hide-123456"));
    assert!(!redacted.contains("deepl-fake-key-for-test"));
    assert!(!redacted.contains("test-secret-key-value-xyz"));
    assert_eq!(TARGET_LANGUAGES[0].0, "zh-CN");
}

// 本地 Mock HTTP 服务器：验证免费通道回退、DeepL 协议与 AI OpenAI 兼容协议。
struct MockServer {
    url: String,
    requests: Arc<Mutex<Vec<(String, String, String)>>>,
    shutdown: Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockServer {
    fn start(routes: fn(&str, &str, &str) -> (u16, String)) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let req_clone = requests.clone();
        let stop = shutdown.clone();
        let handle = std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 4096];
                        loop {
                            match stream.read(&mut tmp) {
                                Ok(0) => break,
                                Ok(n) => {
                                    buf.extend_from_slice(&tmp[..n]);
                                    let text = String::from_utf8_lossy(&buf);
                                    if let Some(idx) = text.find("\r\n\r\n") {
                                        let head = &text[..idx];
                                        let len = head
                                            .lines()
                                            .find_map(|l| {
                                                l.to_ascii_lowercase()
                                                    .strip_prefix("content-length:")
                                                    .and_then(|v| v.trim().parse::<usize>().ok())
                                            })
                                            .unwrap_or(0);
                                        if buf.len() >= idx + 4 + len {
                                            break;
                                        }
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        let text = String::from_utf8_lossy(&buf).to_string();
                        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
                        let mut lines = head.lines();
                        let request_line = lines.next().unwrap_or("").to_string();
                        let path = request_line.split_whitespace().nth(1).unwrap_or("").to_string();
                        let headers = lines.collect::<Vec<_>>().join("\n");
                        req_clone.lock().unwrap().push((
                            path.clone(),
                            headers.clone(),
                            body.to_string(),
                        ));
                        let (status, resp_body) = routes(&path, &headers, body);
                        let reason = if status == 200 { "OK" } else { "Error" };
                        let resp = format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            resp_body.len(),
                            resp_body
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            url: format!("http://{addr}"),
            requests,
            shutdown,
            handle: Some(handle),
        }
    }

    fn endpoints(&self) -> EngineEndpoints {
        EngineEndpoints {
            free_ms_auth: format!("{}/ms/auth", self.url),
            free_ms_translate: format!("{}/ms/translate", self.url),
            free_google: format!("{}/google", self.url),
            deepl_free: format!("{}/deepl/free", self.url),
            deepl_pro: format!("{}/deepl/pro", self.url),
        }
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn mock_routes(path: &str, _headers: &str, body: &str) -> (u16, String) {
    if path.starts_with("/ms/auth") {
        (200, "mock-ms-token".to_string())
    } else if path.starts_with("/ms/translate") {
        let count = serde_json::from_str::<Vec<serde_json::Value>>(body)
            .map(|v| v.len())
            .unwrap_or(1);
        let arr: Vec<serde_json::Value> = (0..count)
            .map(|i| serde_json::json!({"translations":[{"text": format!("微软译文{i}")}]}))
            .collect();
        (200, serde_json::to_string(&arr).unwrap())
    } else if path.starts_with("/google") {
        (
            200,
            r#"[[["谷歌译文","Hello",null,null,10]],null,"en"]"#.to_string(),
        )
    } else if path.starts_with("/deepl/") {
        let body_has_two = body.matches("text=").count() >= 2;
        let n = if body_has_two { 2 } else { 1 };
        let arr: Vec<serde_json::Value> = (0..n)
            .map(|i| serde_json::json!({"text": format!("DeepL译文{i}")}))
            .collect();
        (
            200,
            serde_json::json!({"translations": arr}).to_string(),
        )
    } else if path.ends_with("/chat/completions") {
        (
            200,
            serde_json::json!({
                "choices": [{"message": {"content": "[\"AI译文0\",\"AI译文1\"]"}}]
            })
            .to_string(),
        )
    } else {
        (404, "{}".to_string())
    }
}

#[test]
fn engine_protocols_and_free_fallback_work_over_http() {
    let server = MockServer::start(mock_routes);
    let endpoints = server.endpoints();

    // 免费微软通道成功。
    let mut settings = TranslationSettings::default();
    settings.engine = "free".into();
    settings.free_channel = "microsoft".into();
    let provider = HttpProvider::with_endpoints(settings.clone(), TranslationSecrets::default(), endpoints.clone());
    let out = provider
        .translate_batch(&["Hello".into(), "World".into()])
        .unwrap();
    assert_eq!(out, vec!["微软译文0", "微软译文1"]);

    // 自动通道：优先 Google，Google 可用时绝不白撞微软鉴权地址。
    let server_fail_ms = MockServer::start(|path, headers, body| {
        if path.starts_with("/ms/") {
            (500, "{}".to_string())
        } else {
            mock_routes(path, headers, body)
        }
    });
    let settings_auto = {
        let mut s = settings.clone();
        s.free_channel = "auto".into();
        s
    };
    let provider = HttpProvider::with_endpoints(
        settings_auto.clone(),
        TranslationSecrets::default(),
        server_fail_ms.endpoints(),
    );
    let out = provider.translate_batch(&["Hello".into()]).unwrap();
    assert_eq!(out, vec!["谷歌译文"]);
    let paths: Vec<String> = server_fail_ms
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|(p, _, _)| p.clone())
        .collect();
    assert!(
        !paths.iter().any(|p| p.starts_with("/ms/")),
        "Auto 模式下 Google 成功时不应请求微软通道: {paths:?}"
    );
    assert!(paths.iter().any(|p| p.starts_with("/google")));

    // 自动通道：Google 失败时真实回退微软通道。
    let server_fail_google = MockServer::start(|path, headers, body| {
        if path.starts_with("/google") {
            (400, "bad request".to_string())
        } else if path.starts_with("/ms/") {
            mock_routes(path, headers, body)
        } else {
            (404, "{}".to_string())
        }
    });
    let provider = HttpProvider::with_endpoints(
        settings_auto,
        TranslationSecrets::default(),
        server_fail_google.endpoints(),
    );
    let out = provider.translate_batch(&["Hello".into()]).unwrap();
    assert_eq!(out, vec!["微软译文0"]);
    let paths: Vec<String> = server_fail_google
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|(p, _, _)| p.clone())
        .collect();
    assert!(paths.iter().any(|p| p.starts_with("/google")));
    assert!(paths.iter().any(|p| p.starts_with("/ms/auth")));

    // DeepL 协议（Free / Pro 端点 + 表单 text 批量）。
    let mut deepl_settings = TranslationSettings::default();
    deepl_settings.engine = "deepl".into();
    deepl_settings.deepl_plan = "pro".into();
    let mut secrets = TranslationSecrets::default();
    secrets.deepl_key = "test-deepl-key".into();
    let provider = HttpProvider::with_endpoints(deepl_settings, secrets, endpoints.clone());
    let out = provider
        .translate_batch(&["One".into(), "Two".into()])
        .unwrap();
    assert_eq!(out, vec!["DeepL译文0", "DeepL译文1"]);
    let reqs = server.requests.lock().unwrap();
    let deepl_req = reqs.iter().find(|(p, _, _)| p == "/deepl/pro").expect("deepl pro called");
    assert!(deepl_req.1.contains("DeepL-Auth-Key test-deepl-key"));
    drop(reqs);

    // AI 协议：默认非思考模型、请求含 model 与 JSON 数组解析。
    let mut ai_settings = TranslationSettings::default();
    ai_settings.engine = "ai".into();
    ai_settings.ai_preset = "deepseek".into();
    ai_settings.ai_base_url = format!("{}/v1", server.url);
    ai_settings.ai_model = "deepseek-chat".into();
    let mut ai_secrets = TranslationSecrets::default();
    ai_secrets.set_ai_key(AiPreset::DeepSeek, "test-ai-key");
    let provider = HttpProvider::with_endpoints(ai_settings.clone(), ai_secrets.clone(), endpoints.clone());
    let out = provider
        .translate_batch(&["One".into(), "Two".into()])
        .unwrap();
    assert_eq!(out, vec!["AI译文0", "AI译文1"]);
    {
        let reqs = server.requests.lock().unwrap();
        let ai_req = reqs
            .iter()
            .rev()
            .find(|(p, _, _)| p.ends_with("/chat/completions"))
            .expect("ai request");
        assert!(ai_req.2.contains("\"model\":\"deepseek-chat\""));
        assert!(ai_req.1.contains("Bearer test-ai-key"));
    }

    // 测试连接与划词轻译。
    let msg = test_connection(&settings, &TranslationSecrets::default(), endpoints.clone()).unwrap();
    assert!(msg.contains("连接成功"));
    let selection = provider.translate_selection("Hello", "Context").unwrap();
    assert_eq!(selection.target_lang, "zh-CN");
    assert!(!selection.translation.is_empty());
    let _ = SelectionTranslation::default();
    let _ = TranslationMode::default();
    let _ = AtomicUsize::new(0);
}
