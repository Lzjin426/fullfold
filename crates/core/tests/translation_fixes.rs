//! 盲审修复回归：实时事件时序、取消/缓存竞态、导出分隔、引擎协议与限制。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fullfold_core::translate::engine::{EngineEndpoints, HttpProvider};
use fullfold_core::translate::pipeline::{
    run_pipeline_cancellable, PipelineRequest, TranslateError, TranslationCacheBackend,
    TranslationProvider,
};
use fullfold_core::translate::{
    append_bilingual_markdown, content_hash, extract_blocks, visible_block_ids_for_range, AiPreset,
    ArticleBlock, TranslationKey, TranslationMode, TranslationRecord, TranslationSecrets,
    TranslationSettings,
};

struct SlowProvider {
    calls: AtomicUsize,
    delay_ms: u64,
}

impl TranslationProvider for SlowProvider {
    fn translate_batch(&self, texts: &[String]) -> Result<Vec<String>, TranslateError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(self.delay_ms));
        Ok(texts.iter().map(|t| format!("译:{t}")).collect())
    }
}

#[derive(Default)]
struct MemCache {
    rows: Mutex<HashMap<String, HashMap<String, String>>>,
    saves: AtomicUsize,
}

impl TranslationCacheBackend for MemCache {
    fn load_translations(&self, key: &TranslationKey) -> Result<HashMap<String, String>, String> {
        let k = format!("{}|{}|{}|{}", key.clip_id, key.content_hash, key.target_lang, key.engine_key);
        Ok(self.rows.lock().unwrap().get(&k).cloned().unwrap_or_default())
    }
    fn save_translations(&self, key: &TranslationKey, rows: &[TranslationRecord]) -> Result<(), String> {
        self.saves.fetch_add(1, Ordering::SeqCst);
        let k = format!("{}|{}|{}|{}", key.clip_id, key.content_hash, key.target_lang, key.engine_key);
        let mut guard = self.rows.lock().unwrap();
        let entry = guard.entry(k).or_default();
        for row in rows {
            entry.insert(row.item_id.clone(), row.translated_text.clone());
        }
        Ok(())
    }
}

fn long_markdown() -> String {
    let mut md = String::from("# Field Notes\n\n");
    for i in 1..=12 {
        md.push_str(&format!("Paragraph number {i} has enough real English prose to translate.\n\n"));
        if i == 3 {
            md.push_str("- first list item with words\n- second list item with words\n\n");
        }
        if i == 5 {
            md.push_str("```rust\nlet secret_code = true;\n```\n\n");
        }
    }
    md.push_str("> Quoted sentence worth translating.\n");
    md
}

fn request_for(md: &str, visible: Vec<String>) -> PipelineRequest {
    PipelineRequest {
        key: TranslationKey {
            clip_id: "clip_events".into(),
            content_hash: content_hash(md),
            target_lang: "zh-CN".into(),
            engine_key: "free".into(),
        },
        blocks: extract_blocks(md),
        title: Some("Field Notes".into()),
        visible_block_ids: visible,
        batch_size: 4,
        concurrency: 4,
        force_refresh: false,
    }
}

#[test]
fn visible_batch_events_arrive_realtime_before_rest_completes() {
    let md = long_markdown();
    let blocks = extract_blocks(&md);
    let visible_id = blocks
        .iter()
        .find(|b| b.translatable && b.text.contains("number 5"))
        .map(|b| b.id.clone())
        .expect("paragraph 5 block");
    let req = request_for(&md, vec![visible_id.clone()]);
    let provider = SlowProvider { calls: AtomicUsize::new(0), delay_ms: 70 };
    let cache = MemCache::default();
    let events: Mutex<Vec<(Duration, Vec<String>, Option<String>)>> = Mutex::new(Vec::new());
    let start = Instant::now();
    let outcome = run_pipeline_cancellable(&req, &provider, &cache, None, &|ev| {
        events.lock().unwrap().push((start.elapsed(), ev.block_ids, ev.error));
    })
    .unwrap();
    let total = start.elapsed();
    assert!(!outcome.cancelled);
    let events = events.lock().unwrap();
    assert_eq!(events.len(), outcome.requests.max(1));
    assert!(
        events[0].1.contains(&visible_id),
        "first event must be the viewport batch: {:?}",
        events[0].1
    );
    assert!(
        events[0].0 + Duration::from_millis(25) < total,
        "first visible event arrived {:?} but total was {:?} (not realtime)",
        events[0].0,
        total
    );
    assert_eq!(events[0].2, None);
}

#[test]
fn cancel_token_prevents_batch_requests_and_cache_writes() {
    let md = long_markdown();
    let req = request_for(&md, Vec::new());
    // 预取消：0 请求、0 写入。
    let cancel = AtomicBool::new(true);
    let provider = SlowProvider { calls: AtomicUsize::new(0), delay_ms: 0 };
    let cache = MemCache::default();
    let outcome = run_pipeline_cancellable(&req, &provider, &cache, Some(&cancel), &|_| {}).unwrap();
    assert!(outcome.cancelled);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert_eq!(cache.saves.load(Ordering::SeqCst), 0);

    // 在飞期间取消（模拟清缓存/切文章）：已返回批次也不得写缓存或推送成功事件。
    struct CancelOnCall<'a> {
        token: &'a AtomicBool,
    }
    impl TranslationProvider for CancelOnCall<'_> {
        fn translate_batch(&self, texts: &[String]) -> Result<Vec<String>, TranslateError> {
            self.token.store(true, Ordering::SeqCst);
            Ok(texts.iter().map(|t| format!("译:{t}")).collect())
        }
    }
    let cancel2 = AtomicBool::new(false);
    let provider2 = CancelOnCall { token: &cancel2 };
    let cache2 = MemCache::default();
    let events = Mutex::new(0usize);
    let outcome2 = run_pipeline_cancellable(&req, &provider2, &cache2, Some(&cancel2), &|_| {
        *events.lock().unwrap() += 1;
    })
    .unwrap();
    assert!(outcome2.cancelled);
    assert_eq!(cache2.saves.load(Ordering::SeqCst), 0, "cancelled batch must not write cache");
    assert!(cache2.load_translations(&req.key).unwrap().is_empty());
    assert_eq!(*events.lock().unwrap(), 0);
}

#[test]
fn bilingual_export_separates_every_translation_with_blank_line() {
    let md = "# Title\n\nPara one.\n\nPara two.\n\n- item one\n- item two\n\n> Quote here.\n";
    let blocks = extract_blocks(&md);
    let map: HashMap<String, String> = blocks
        .iter()
        .flat_map(|b| b.units.iter())
        .filter(|u| u.translatable)
        .map(|u| (u.id.clone(), format!("译:{}", u.source)))
        .collect();
    let out = append_bilingual_markdown(&md, &blocks, &map, TranslationMode::Bilingual);
    assert!(out.contains("# Title\n\n译:Title\n\nPara one."), "{out}");
    assert!(out.contains("Para one.\n\n译:Para one.\n\nPara two."), "{out}");
    assert!(out.contains("Para two.\n\n译:Para two.\n\n- item one"), "{out}");
    // 列表译文保留列表结构与项数（不再压平成单段）。
    assert!(out.contains("- item one\n- item two\n\n- 译:item one\n- 译:item two"), "{out}");
    assert!(out.contains("> Quote here.\n\n> 译:Quote here."), "{out}");
    assert!(!out.contains("译:Para one.\nPara two."), "{out}");
    assert!(!out.contains("译:Title\n#"), "{out}");
}

#[test]
fn list_and_table_text_are_translatable_but_code_links_formulas_are_not() {
    let md = "- list item with words\n- second item\n\n| Name | Value |\n| --- | --- |\n| alpha | beta |\n\n```\ncode\n```\n\nhttps://example.com\n\n$$\nx=1\n$$\n";
    let blocks = extract_blocks(md);
    let list = blocks.iter().find(|b| b.text.contains("list item")).expect("list block");
    assert!(list.translatable);
    let table = blocks.iter().find(|b| b.text.contains("alpha")).expect("table block");
    assert!(table.translatable);
    assert!(!table.text.contains("---"));
    assert!(blocks.iter().filter(|b| b.kind == fullfold_core::translate::BlockKind::CodeBlock).all(|b| !b.translatable));
    assert!(blocks.iter().find(|b| b.text.contains("https://example.com")).is_some_and(|b| !b.translatable));
    assert!(blocks.iter().filter(|b| b.kind == fullfold_core::translate::BlockKind::Formula).all(|b| !b.translatable));
}

// ---------------- 引擎协议修复 ----------------

struct MiniServer {
    url: String,
    requests: Arc<Mutex<Vec<(String, String, String)>>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MiniServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&str, &str, &str) -> (u16, String) + Send + 'static,
    {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let reqs = requests.clone();
        let stop = shutdown.clone();
        let handle = std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 4096];
                        let mut header_end = None;
                        let mut content_len = 0usize;
                        loop {
                            let n = match stream.read(&mut tmp) {
                                Ok(0) | Err(_) => break,
                                Ok(n) => n,
                            };
                            buf.extend_from_slice(&tmp[..n]);
                            if header_end.is_none() {
                                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                    header_end = Some(pos + 4);
                                    let head = String::from_utf8_lossy(&buf[..pos]);
                                    for line in head.lines() {
                                        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                                            content_len = v.trim().parse().unwrap_or(0);
                                        }
                                    }
                                }
                            }
                            if let Some(he) = header_end {
                                if buf.len() >= he + content_len {
                                    break;
                                }
                            }
                        }
                        let Some(he) = header_end else { continue };
                        let head = String::from_utf8_lossy(&buf[..he]).to_string();
                        let path = head
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("/")
                            .to_string();
                        let body = String::from_utf8_lossy(&buf[he..]).to_string();
                        reqs.lock().unwrap().push((path.clone(), head.clone(), body.clone()));
                        let (status, resp_body) = handler(&path, &head, &body);
                        let resp = format!(
                            "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            resp_body.len(),
                            resp_body
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            url: format!("http://{}", addr),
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

impl Drop for MiniServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn ai_route(path: &str, _headers: &str, body: &str) -> (u16, String) {
    if path.starts_with("/huge") {
        return (200, "x".repeat(2 * 1024 * 1024 + 64));
    }
    if path.ends_with("/chat/completions") {
        let n = serde_json::from_str::<Vec<String>>(
            serde_json::from_str::<serde_json::Value>(body)
                .ok()
                .and_then(|v| v.pointer("/messages/1/content").and_then(|c| c.as_str()).and_then(|s| serde_json::from_str::<Vec<String>>(s).ok()))
                .map(|v| serde_json::to_string(&v).unwrap_or_default())
                .as_deref()
                .unwrap_or("[]"),
        )
        .map(|v| v.len())
        .unwrap_or(1)
        .max(1);
        let arr: Vec<String> = (0..n).map(|i| format!("AI{i}")).collect();
        let content = serde_json::to_string(&arr).unwrap();
        return (200, serde_json::json!({"choices":[{"message":{"content":content}}]}).to_string());
    }
    (404, "{}".to_string())
}

#[test]
fn ai_requests_disable_slow_thinking_or_reject_thinking_models() {
    let server = MiniServer::start(ai_route);
    let endpoints = server.endpoints();
    let cases: [(AiPreset, &str, &str); 5] = [
        (AiPreset::DeepSeek, "deepseek-chat", "\"thinking\":{\"type\":\"disabled\"}"),
        (AiPreset::SiliconFlow, "Qwen/Qwen2.5-7B-Instruct", "\"enable_thinking\":false"),
        (AiPreset::Ollama, "qwen2.5:7b", "\"think\":false"),
        (AiPreset::OpenRouter, "openai/gpt-4.1-mini", "\"reasoning\":{\"enabled\":false}"),
        (AiPreset::OpenAi, "gpt-4.1-mini", "\"model\":\"gpt-4.1-mini\""),
    ];
    for (preset, model, expected) in cases {
        let mut settings = TranslationSettings::default();
        settings.engine = "ai".into();
        settings.ai_preset = preset.as_str().into();
        settings.ai_base_url = format!("{}/v1", server.url);
        settings.ai_model = model.into();
        let mut secrets = TranslationSecrets::default();
        secrets.set_ai_key(preset, "fixture-key");
        let provider = HttpProvider::with_endpoints(settings, secrets, endpoints.clone());
        provider.translate_batch(&["One".into()]).unwrap();
        let reqs = server.requests.lock().unwrap();
        let last = reqs.iter().rev().find(|(p, _, _)| p.ends_with("/chat/completions")).unwrap();
        assert!(
            last.2.contains(expected),
            "preset={preset:?} body must contain {expected}: {}",
            last.2
        );
    }
    // 不兼容关闭参数的预设拒绝慢思考模型。
    for (preset, model) in [
        (AiPreset::DeepSeek, "deepseek-reasoner"),
        (AiPreset::OpenAi, "o3-mini"),
        (AiPreset::Gemini, "gemini-2.5-flash"),
    ] {
        let mut settings = TranslationSettings::default();
        settings.engine = "ai".into();
        settings.ai_preset = preset.as_str().into();
        settings.ai_base_url = format!("{}/v1", server.url);
        settings.ai_model = model.into();
        let mut secrets = TranslationSecrets::default();
        secrets.set_ai_key(preset, "fixture-key");
        let provider = HttpProvider::with_endpoints(settings, secrets, endpoints.clone());
        let err = provider.translate_batch(&["One".into()]).unwrap_err();
        assert!(err.to_string().contains("慢思考"), "{preset:?}/{model}: {err}");
    }
}

#[test]
fn deepl_omits_source_lang_and_uses_free_or_pro_endpoint() {
    let server = MiniServer::start(|path, _h, body| {
        if path.starts_with("/deepl/") {
            let n = body.matches("text=").count().max(1);
            let arr: Vec<serde_json::Value> = (0..n)
                .map(|i| serde_json::json!({"text": format!("译{i}")}))
                .collect();
            (200, serde_json::json!({"translations": arr}).to_string())
        } else {
            (404, "{}".to_string())
        }
    });
    let endpoints = server.endpoints();
    for (plan, path) in [("free", "/deepl/free"), ("pro", "/deepl/pro")] {
        let mut settings = TranslationSettings::default();
        settings.engine = "deepl".into();
        settings.deepl_plan = plan.into();
        let mut secrets = TranslationSecrets::default();
        settings.deepl_plan = plan.into();
        secrets.deepl_key = "fixture-deepl".into();
        let provider = HttpProvider::with_endpoints(settings, secrets, endpoints.clone());
        provider.translate_batch(&["One".into(), "Two".into()]).unwrap();
        let reqs = server.requests.lock().unwrap();
        let req = reqs.iter().rev().find(|(p, _, _)| p == path).expect("deepl endpoint");
        assert!(req.2.contains("target_lang=ZH-HANS"), "{}", req.2);
        assert!(!req.2.contains("source_lang"), "auto source must omit source_lang: {}", req.2);
        assert!(!req.2.contains("source_lang=auto"), "{}", req.2);
    }
}

#[test]
fn auto_free_prefers_google_and_never_hits_broken_microsoft_auth_when_google_works() {
    let auth_hits = Arc::new(AtomicUsize::new(0));
    let google_hits = Arc::new(AtomicUsize::new(0));
    let auth_hits_c = auth_hits.clone();
    let google_hits_c = google_hits.clone();
    let server = MiniServer::start(move |path, _h, _body| {
        if path.starts_with("/ms/auth") {
            auth_hits_c.fetch_add(1, Ordering::SeqCst);
            return (404, "Not Found".to_string());
        }
        if path.starts_with("/google") {
            google_hits_c.fetch_add(1, Ordering::SeqCst);
            return (200, r#"[[["谷歌译文","x",null,null,10]],null,"en"]"#.to_string());
        }
        (500, "{}".to_string())
    });
    let mut settings = TranslationSettings::default();
    settings.engine = "free".into();
    settings.free_channel = "auto".into();
    let provider = HttpProvider::with_endpoints(settings, TranslationSecrets::default(), server.endpoints());
    let out = provider.translate_batch(&["Hello".into()]).unwrap();
    assert_eq!(out, vec!["谷歌译文"]);
    assert_eq!(
        auth_hits.load(Ordering::SeqCst),
        0,
        "Auto 模式下 Google 可用时绝不能再先撞失效的微软鉴权 404"
    );
    assert!(google_hits.load(Ordering::SeqCst) >= 1);
}

#[test]
fn google_free_channel_retries_transient_500_and_succeeds_on_third_attempt() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_c = attempts.clone();
    let server = MiniServer::start(move |path, _h, _body| {
        if path.starts_with("/google") {
            let n = attempts_c.fetch_add(1, Ordering::SeqCst) + 1;
            if n <= 2 {
                return (500, "<html>Error 500 (Server Error)!!1</html>".to_string());
            }
            return (200, r#"[[["重试成功","x",null,null,10]],null,"en"]"#.to_string());
        }
        (404, "{}".to_string())
    });
    let mut settings = TranslationSettings::default();
    settings.engine = "free".into();
    settings.free_channel = "google".into();
    let provider = HttpProvider::with_endpoints(settings, TranslationSecrets::default(), server.endpoints());
    let out = provider.translate_batch(&["Hello".into()]).unwrap();
    assert_eq!(out, vec!["重试成功"]);
    assert_eq!(attempts.load(Ordering::SeqCst), 3, "前两次 500 应触发短退避重试并第三次成功");
}

#[test]
fn google_free_channel_does_not_retry_non_429_client_errors() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_c = attempts.clone();
    let server = MiniServer::start(move |path, _h, _body| {
        if path.starts_with("/google") {
            attempts_c.fetch_add(1, Ordering::SeqCst);
            return (400, "bad request".to_string());
        }
        (404, "{}".to_string())
    });
    let mut settings = TranslationSettings::default();
    settings.engine = "free".into();
    settings.free_channel = "google".into();
    let provider = HttpProvider::with_endpoints(settings, TranslationSecrets::default(), server.endpoints());
    let err = provider.translate_batch(&["Hello".into()]).unwrap_err();
    assert!(matches!(err, TranslateError::Http(400, _)), "{err}");
    assert_eq!(attempts.load(Ordering::SeqCst), 1, "4xx（429 除外）不得重试");
}

#[test]
fn pipeline_isolates_persistent_segment_failure_in_free_google_batch_and_retry_merges() {
    let failing = Arc::new(AtomicBool::new(true));
    let failing_c = failing.clone();
    let google_requests = Arc::new(AtomicUsize::new(0));
    let google_requests_c = google_requests.clone();
    let server = MiniServer::start(move |path, _h, _body| {
        if path.starts_with("/google") {
            google_requests_c.fetch_add(1, Ordering::SeqCst);
            if failing_c.load(Ordering::SeqCst) && path.contains("SEG2") {
                return (500, "<html>Error 500 (Server Error)!!1</html>".to_string());
            }
            return (200, r#"[[["谷歌译文","x",null,null,10]],null,"en"]"#.to_string());
        }
        (404, "{}".to_string())
    });
    let md = "First paragraph alpha.\n\nSEG2 second paragraph.\n\nThird paragraph gamma.\n\nFourth paragraph delta.\n";
    let blocks = extract_blocks(md);
    let seg2 = blocks
        .iter()
        .find(|b| b.text.contains("SEG2"))
        .map(|b| b.id.clone())
        .expect("SEG2 block");
    let mut settings = TranslationSettings::default();
    settings.engine = "free".into();
    settings.free_channel = "google".into();
    let provider = HttpProvider::with_endpoints(settings, TranslationSecrets::default(), server.endpoints());
    let cache = MemCache::default();
    let req = PipelineRequest {
        key: TranslationKey {
            clip_id: "clip_seg".into(),
            content_hash: content_hash(md),
            target_lang: "zh-CN".into(),
            engine_key: "free".into(),
        },
        blocks: blocks.clone(),
        title: None,
        visible_block_ids: blocks.iter().map(|b| b.id.clone()).collect(),
        batch_size: 4,
        concurrency: 2,
        force_refresh: false,
    };
    let outcome = run_pipeline_cancellable(&req, &provider, &cache, None, &|_| {}).unwrap();
    assert_eq!(outcome.translations.len(), 3, "其余 3 段必须成功译出并落盘");
    assert_eq!(outcome.failed_block_ids, vec![seg2.clone()], "仅第 2 段标失败");
    assert_eq!(outcome.failed_batches.len(), 1);
    assert_eq!(outcome.failed_batches[0].0, vec![seg2.clone()]);
    let cached = cache.load_translations(&req.key).unwrap();
    assert_eq!(cached.len(), 3);
    assert!(!cached.contains_key(&seg2));

    // 恢复 200 后重试：只请求缺失的第 2 段并成功合入。
    failing.store(false, Ordering::SeqCst);
    let before_retry = google_requests.load(Ordering::SeqCst);
    let retry_outcome = run_pipeline_cancellable(&req, &provider, &cache, None, &|_| {}).unwrap();
    assert!(retry_outcome.failed_batches.is_empty());
    assert_eq!(retry_outcome.translations.len(), 4);
    assert_eq!(cache.load_translations(&req.key).unwrap().len(), 4);
    assert_eq!(
        google_requests.load(Ordering::SeqCst) - before_retry,
        1,
        "重试只应请求缺失的那一段"
    );
}

#[test]
fn microsoft_auth_404_is_negatively_cached_for_the_session() {
    let auth_hits = Arc::new(AtomicUsize::new(0));
    let auth_hits_c = auth_hits.clone();
    let server = MiniServer::start(move |path, _h, _body| {
        if path.starts_with("/ms/auth") {
            auth_hits_c.fetch_add(1, Ordering::SeqCst);
            return (404, "Not Found".to_string());
        }
        (500, "{}".to_string())
    });
    let mut settings = TranslationSettings::default();
    settings.engine = "free".into();
    settings.free_channel = "microsoft".into();
    let provider = HttpProvider::with_endpoints(settings, TranslationSecrets::default(), server.endpoints());
    assert!(provider.translate_batch(&["One".into()]).is_err());
    assert!(provider.translate_batch(&["Two".into()]).is_err());
    assert_eq!(
        auth_hits.load(Ordering::SeqCst),
        1,
        "微软鉴权 404 应在会话内负缓存，后续批次不再重复撞地址"
    );
}

#[test]
fn microsoft_token_reused_across_batches_and_response_limits_and_base_url_guarded() {
    let server = MiniServer::start(|path, _h, body| {
        if path.starts_with("/huge") {
            return (200, "x".repeat(2 * 1024 * 1024 + 64));
        }
        if path.starts_with("/ms/auth") {
            (200, "mock-ms-token".to_string())
        } else if path.starts_with("/ms/translate") {
            let n = serde_json::from_str::<Vec<serde_json::Value>>(body).map(|v| v.len()).unwrap_or(1);
            let arr: Vec<serde_json::Value> = (0..n)
                .map(|i| serde_json::json!({"translations":[{"text": format!("译{i}")}]}))
                .collect();
            (200, serde_json::to_string(&arr).unwrap())
        } else if path.starts_with("/google") {
            (200, r#"[[["谷歌译文","x",null,null,10]],null,"en"]"#.to_string())
        } else {
            (404, "{}".to_string())
        }
    });
    let endpoints = server.endpoints();
    let mut settings = TranslationSettings::default();
    settings.engine = "free".into();
    settings.free_channel = "microsoft".into();
    let provider = HttpProvider::with_endpoints(settings, TranslationSecrets::default(), endpoints.clone());
    provider.translate_batch(&["One".into()]).unwrap();
    provider.translate_batch(&["Two".into()]).unwrap();
    let auth_count = server
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|(p, _, _)| p.starts_with("/ms/auth"))
        .count();
    assert_eq!(auth_count, 1, "MS auth token must be reused across batches");

    // 响应体上限。
    let mut huge_settings = TranslationSettings::default();
    huge_settings.engine = "ai".into();
    huge_settings.ai_preset = "openai".into();
    huge_settings.ai_base_url = format!("{}/huge", server.url);
    huge_settings.ai_model = "gpt-4.1-mini".into();
    let mut secrets = TranslationSecrets::default();
    secrets.set_ai_key(AiPreset::OpenAi, "fixture-key");
    let huge_provider = HttpProvider::with_endpoints(huge_settings, secrets.clone(), endpoints.clone());
    let err = huge_provider.translate_batch(&["One".into()]).unwrap_err();
    assert!(err.to_string().contains("响应体"), "expected body limit error: {err}");

    // Base URL scheme 与内置 https 策略。
    let mut bad = TranslationSettings::default();
    bad.engine = "ai".into();
    bad.ai_preset = "openai".into();
    bad.ai_model = "gpt-4.1-mini".into();
    bad.ai_base_url = "ftp://example.com/v1".into();
    let err = HttpProvider::with_endpoints(bad, secrets.clone(), endpoints.clone())
        .translate_batch(&["One".into()])
        .unwrap_err();
    assert!(err.to_string().contains("http/https") || err.to_string().contains("不支持"), "{err}");
    let mut insecure = TranslationSettings::default();
    insecure.engine = "ai".into();
    insecure.ai_preset = "openai".into();
    insecure.ai_model = "gpt-4.1-mini".into();
    insecure.ai_base_url = "http://example.com/v1".into();
    let err = HttpProvider::with_endpoints(insecure, secrets, endpoints)
        .translate_batch(&["One".into()])
        .unwrap_err();
    assert!(err.to_string().contains("HTTPS"), "{err}");
    let _ = visible_block_ids_for_range;
    let _: Vec<ArticleBlock> = Vec::new();
}
