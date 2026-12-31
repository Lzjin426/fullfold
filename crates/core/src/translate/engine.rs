//! 三档极速翻译引擎的纯 Rust HTTP 实现（ureq，Windows / macOS 行为一致）。
//!
//! - 免费极速机翻：Google 免费通道优先（当前实测可用），失败自动回退微软 Edge 通道；
//! - DeepL API：Free / Pro 官方接口；
//! - AI 大模型：OpenAI 兼容 `/chat/completions`，7 家预设默认非思考极速模型。

use std::io::Read;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::pipeline::{TranslateError, TranslationProvider};
use super::{
    normalize_target_lang, target_lang_english_name, AiPreset, DeeplPlan, EngineKind, FreeChannel,
    SelectionTranslation, TermGloss, TranslationSecrets, TranslationSettings,
};

/// 生产环境各引擎端点（测试可替换为本地 Mock 服务）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineEndpoints {
    /// 微软 Edge 翻译鉴权令牌地址。
    pub free_ms_auth: String,
    /// 微软 Edge 翻译地址（不含 query）。
    pub free_ms_translate: String,
    /// Google 免费翻译地址。
    pub free_google: String,
    /// DeepL 免费版地址。
    pub deepl_free: String,
    /// DeepL 专业版地址。
    pub deepl_pro: String,
}

impl Default for EngineEndpoints {
    fn default() -> Self {
        Self {
            free_ms_auth: "https://edge.microsoft.com/translate/auth".to_string(),
            free_ms_translate:
                "https://api-edge.cognitive.microsofttranslator.com/translate".to_string(),
            free_google: "https://translate.googleapis.com/translate_a/single".to_string(),
            deepl_free: "https://api-free.deepl.com/v2/translate".to_string(),
            deepl_pro: "https://api.deepl.com/v2/translate".to_string(),
        }
    }
}

/// 免费通道短退避重试：最多重试 3 次（200ms → 500ms → 1s，带轻微抖动）。
const FREE_RETRY_DELAYS_MS: [u64; 3] = [200, 500, 1000];
/// 微软鉴权令牌有效期（约 8 分钟内跨批次复用）。
const MS_TOKEN_TTL: Duration = Duration::from_secs(8 * 60);
/// 微软鉴权失败负缓存时长：会话内不再重复撞已失效的鉴权地址。
const MS_AUTH_NEGATIVE_TTL: Duration = Duration::from_secs(8 * 60);

/// 微软免费通道鉴权缓存状态。
enum MsAuthState {
    Empty,
    Token { token: String, fetched_at: Instant },
    Unavailable { until: Instant, reason: TranslateError },
}

/// 真实 HTTP 翻译提供方。
pub struct HttpProvider {
    settings: TranslationSettings,
    secrets: TranslationSecrets,
    endpoints: EngineEndpoints,
    connect_timeout: Duration,
    read_timeout: Duration,
    /// 微软免费通道鉴权令牌缓存（约 8 分钟内跨批次复用，避免每批重复取令牌）。
    ms_token: Mutex<MsAuthState>,
}

impl HttpProvider {
    /// 使用默认生产端点构造。
    pub fn new(settings: TranslationSettings, secrets: TranslationSecrets) -> Self {
        Self::with_endpoints(settings, secrets, EngineEndpoints::default())
    }

    /// 指定端点构造（测试 / 本地 Mock 用）。
    pub fn with_endpoints(
        settings: TranslationSettings,
        secrets: TranslationSecrets,
        endpoints: EngineEndpoints,
    ) -> Self {
        Self {
            settings,
            secrets,
            endpoints,
            connect_timeout: Duration::from_secs(10),
            read_timeout: Duration::from_secs(25),
            ms_token: Mutex::new(MsAuthState::Empty),
        }
    }

    /// 自定义超时（真机联调与单测用）。
    pub fn with_timeouts(mut self, connect: Duration, read: Duration) -> Self {
        self.connect_timeout = connect;
        self.read_timeout = read;
        self
    }

    fn agent(&self, url: &str) -> ureq::Agent {
        let is_local = url.contains("127.0.0.1") || url.contains("localhost") || url.contains("[::1]");
        if is_local {
            crate::net::direct_agent_with_timeouts(
                self.connect_timeout,
                self.read_timeout,
                3,
            )
        } else {
            crate::net::agent_with_timeouts(self.connect_timeout, self.read_timeout, 3)
        }
    }

    fn translate_free(&self, texts: &[String]) -> Result<Vec<String>, TranslateError> {
        let channel = FreeChannel::from_wire(&self.settings.free_channel);
        let result = match channel {
            FreeChannel::Microsoft => self.translate_microsoft(texts),
            FreeChannel::Google => self.translate_google(texts),
            FreeChannel::Auto => match self.translate_google(texts) {
                Ok(out) => Ok(out),
                Err(google_err) => match self.translate_microsoft(texts) {
                    Ok(out) => Ok(out),
                    Err(ms_err) => Err(TranslateError::Network(format!(
                        "Google 通道失败（{google_err}）；微软通道失败（{ms_err}）"
                    ))),
                },
            },
        };
        if let Err(err) = &result {
            self.log_free_failure(err);
        }
        result
    }

    /// 免费通道逐段翻译（每段独立请求/独立失败，不让整批陪葬）。
    fn translate_free_split(&self, texts: &[String]) -> Vec<Result<String, TranslateError>> {
        let channel = FreeChannel::from_wire(&self.settings.free_channel);
        let results = match channel {
            FreeChannel::Microsoft => {
                uniform_split_results(self.translate_microsoft(texts), texts.len())
            }
            FreeChannel::Google => self.translate_google_split(texts),
            FreeChannel::Auto => self.translate_free_auto_split(texts),
        };
        let failures: Vec<&TranslateError> =
            results.iter().filter_map(|result| result.as_ref().err()).collect();
        if let Some(first) = failures.first() {
            self.log_free_failure(&TranslateError::Network(format!(
                "{} 段翻译失败，首个原因：{first}",
                failures.len()
            )));
        }
        results
    }

    /// Auto：先按段走 Google；仅对失败段回退微软整批。
    fn translate_free_auto_split(&self, texts: &[String]) -> Vec<Result<String, TranslateError>> {
        let mut results = self.translate_google_split(texts);
        let failed_indices: Vec<usize> = results
            .iter()
            .enumerate()
            .filter_map(|(ix, result)| result.is_err().then_some(ix))
            .collect();
        if failed_indices.is_empty() {
            return results;
        }
        let failed_texts: Vec<String> = failed_indices
            .iter()
            .map(|&ix| texts[ix].clone())
            .collect();
        match self.translate_microsoft(&failed_texts) {
            Ok(ms_out) if ms_out.len() == failed_texts.len() => {
                for (slot, translated) in failed_indices.into_iter().zip(ms_out) {
                    results[slot] = Ok(translated);
                }
            }
            Ok(out) => {
                let ms_err = TranslateError::Parse(format!(
                    "微软译文数量不匹配：期望 {}，实际 {}",
                    failed_texts.len(),
                    out.len()
                ));
                merge_auto_errors(&mut results, &failed_indices, &ms_err);
            }
            Err(ms_err) => merge_auto_errors(&mut results, &failed_indices, &ms_err),
        }
        results
    }

    /// 免费通道最终失败时记录一条脱敏错误摘要（绝不输出任何 Key / 正文 query）。
    fn log_free_failure(&self, summary: &TranslateError) {
        let line = free_failure_log_line(summary, &self.secrets.all_values());
        eprintln!("[fullfold-translate] {line}");
    }

    /// 免费通道可重试操作：网络/超时/429/5xx 最多 3 次短退避重试，4xx（除 429）不重试。
    fn free_retry<T>(
        &self,
        mut operation: impl FnMut() -> Result<T, TranslateError>,
    ) -> Result<T, TranslateError> {
        let mut attempt = 0usize;
        loop {
            match operation() {
                Ok(value) => return Ok(value),
                Err(err) if err.is_retryable() && attempt < FREE_RETRY_DELAYS_MS.len() => {
                    let delay_ms = free_retry_delay_ms(attempt);
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(delay_ms));
                }
                Err(err) => return Err(err),
            }
        }
    }

    fn microsoft_token(&self) -> Result<String, TranslateError> {
        let now = Instant::now();
        if let Ok(guard) = self.ms_token.lock() {
            match &*guard {
                MsAuthState::Token { token, fetched_at }
                    if !token.is_empty() && fetched_at.elapsed() < MS_TOKEN_TTL =>
                {
                    return Ok(token.clone());
                }
                MsAuthState::Unavailable { until, reason } if *until > now => {
                    return Err(reason.clone());
                }
                _ => {}
            }
        }
        let fetched = self.free_retry(|| {
            let agent = self.agent(&self.endpoints.free_ms_auth);
            let auth_resp = agent
                .get(&self.endpoints.free_ms_auth)
                .set("User-Agent", crate::capture::BROWSER_UA)
                .call()
                .map_err(map_transport_error)?;
            let token = read_body(auth_resp)?;
            let token = token.trim().trim_matches('"').to_string();
            if token.is_empty() {
                return Err(TranslateError::Auth("微软翻译令牌为空".to_string()));
            }
            Ok(token)
        });
        match fetched {
            Ok(token) => {
                if let Ok(mut guard) = self.ms_token.lock() {
                    *guard = MsAuthState::Token {
                        token: token.clone(),
                        fetched_at: Instant::now(),
                    };
                }
                Ok(token)
            }
            Err(err) => {
                if let Ok(mut guard) = self.ms_token.lock() {
                    *guard = MsAuthState::Unavailable {
                        until: Instant::now() + MS_AUTH_NEGATIVE_TTL,
                        reason: err.clone(),
                    };
                }
                Err(err)
            }
        }
    }

    fn translate_microsoft(&self, texts: &[String]) -> Result<Vec<String>, TranslateError> {
        let token = self.microsoft_token()?;
        let to = microsoft_lang(&self.settings.target_lang_code());
        let url = format!(
            "{}?api-version=3.0&from=&to={}",
            self.endpoints.free_ms_translate, to
        );
        let payload: Vec<serde_json::Value> = texts
            .iter()
            .map(|text| serde_json::json!({ "Text": text }))
            .collect();
        let body = serde_json::to_string(&payload)
            .map_err(|e| TranslateError::Parse(e.to_string()))?;
        let agent = self.agent(&url);
        self.free_retry(|| {
            let resp = agent
                .post(&url)
                .set("User-Agent", crate::capture::BROWSER_UA)
                .set("Authorization", &format!("Bearer {token}"))
                .set("Content-Type", "application/json")
                .send_string(&body)
                .map_err(map_transport_error)?;
            let raw = read_body(resp)?;
            parse_microsoft_response(&raw, texts.len())
        })
    }

    fn translate_google(&self, texts: &[String]) -> Result<Vec<String>, TranslateError> {
        let tl = google_lang(&self.settings.target_lang_code());
        let agent = self.agent(&self.endpoints.free_google);
        let mut out = Vec::with_capacity(texts.len());
        for text in texts {
            out.push(self.translate_google_one(&agent, tl, text)?);
        }
        Ok(out)
    }

    fn translate_google_split(&self, texts: &[String]) -> Vec<Result<String, TranslateError>> {
        let tl = google_lang(&self.settings.target_lang_code());
        let agent = self.agent(&self.endpoints.free_google);
        texts
            .iter()
            .map(|text| self.translate_google_one(&agent, tl, text))
            .collect()
    }

    fn translate_google_one(
        &self,
        agent: &ureq::Agent,
        tl: &str,
        text: &str,
    ) -> Result<String, TranslateError> {
        const GOOGLE_MAX_QUERY_URL: usize = 1800;
        let build_url = |chunk: &str| {
            let mut serializer = url::form_urlencoded::Serializer::new(String::new());
            serializer
                .append_pair("client", "gtx")
                .append_pair("sl", "auto")
                .append_pair("tl", tl)
                .append_pair("dt", "t")
                .append_pair("q", chunk);
            format!("{}?{}", self.endpoints.free_google, serializer.finish())
        };
        let url = build_url(text);
        if url.len() > GOOGLE_MAX_QUERY_URL && text.chars().count() > 80 {
            // 免费 Google 走 GET query：超长文本按句子/空白分片请求后拼接，避免 414/URL 截断。
            let budget = (text.chars().count() / 2).clamp(80, 400);
            let chunks = super::split_text_chunks(text, budget);
            if chunks.len() > 1 {
                let mut out = Vec::with_capacity(chunks.len());
                for chunk in chunks {
                    if chunk.trim().is_empty() {
                        continue;
                    }
                    out.push(self.translate_google_one(agent, tl, &chunk)?);
                }
                return Ok(out.join(" "));
            }
        }
        self.free_retry(|| {
            let resp = agent
                .get(&url)
                .set("User-Agent", crate::capture::BROWSER_UA)
                .call()
                .map_err(map_transport_error)?;
            let raw = read_body(resp)?;
            parse_google_response(&raw)
        })
    }

    fn translate_deepl(&self, texts: &[String]) -> Result<Vec<String>, TranslateError> {
        let key = self.secrets.deepl_key.trim();
        if key.is_empty() {
            return Err(TranslateError::Config(
                "尚未配置 DeepL API Key".to_string(),
            ));
        }
        let plan = DeeplPlan::from_wire(&self.settings.deepl_plan);
        let url = match plan {
            DeeplPlan::Free => self.endpoints.deepl_free.as_str(),
            DeeplPlan::Pro => self.endpoints.deepl_pro.as_str(),
        };
        let target = deepl_lang(&self.settings.target_lang_code());
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        for text in texts {
            serializer.append_pair("text", text);
        }
        // 自动检测源语言：DeepL 协议要求省略 source_lang（传 auto 会被判无效语言）。
        serializer.append_pair("target_lang", target);
        let body = serializer.finish();
        let agent = self.agent(url);
        let resp = agent
            .post(url)
            .set("User-Agent", crate::capture::BROWSER_UA)
            .set("Authorization", &format!("DeepL-Auth-Key {key}"))
            .set("Content-Type", "application/x-www-form-urlencoded")
            .send_string(&body)
            .map_err(map_transport_error)?;
        let raw = read_body(resp)?;
        parse_deepl_response(&raw, texts.len())
    }

    /// 校验 AI 端点（scheme http/https、内置服务商强制 https、本地/自定义例外）并返回 URL/模型/密钥。
    fn ai_endpoint(&self, preset: AiPreset) -> Result<(String, String, String), TranslateError> {
        let base = self.settings.ai_base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            return Err(TranslateError::Config("AI Base URL 为空".to_string()));
        }
        validate_ai_base_url(base, preset)?;
        let model = self.settings.ai_model.trim().to_string();
        if model.is_empty() {
            return Err(TranslateError::Config("AI 模型名为空".to_string()));
        }
        let key = self.secrets.ai_key(preset).trim().to_string();
        if preset.needs_api_key() && key.is_empty() {
            return Err(TranslateError::Config(format!(
                "尚未配置 {} API Key",
                preset.label()
            )));
        }
        let url = if base.ends_with("/chat/completions") {
            base.to_string()
        } else {
            format!("{base}/chat/completions")
        };
        Ok((url, model, key))
    }

    fn translate_ai(&self, texts: &[String]) -> Result<Vec<String>, TranslateError> {
        let preset = AiPreset::from_wire(&self.settings.ai_preset);
        let (url, model, key) = self.ai_endpoint(preset)?;
        let lang = target_lang_english_name(&self.settings.target_lang_code());
        let system = translation_system_prompt(lang, texts.len());
        let user = serde_json::to_string(texts).map_err(|e| TranslateError::Parse(e.to_string()))?;
        let payload = ai_payload(preset, &model, &system, &user)?;
        let body = serde_json::to_string(&payload)
            .map_err(|e| TranslateError::Parse(e.to_string()))?;
        let agent = self.agent(&url);
        let mut req = agent
            .post(&url)
            .set("User-Agent", crate::capture::BROWSER_UA)
            .set("Content-Type", "application/json");
        if !key.is_empty() {
            req = req.set("Authorization", &format!("Bearer {key}"));
        }
        let resp = req.send_string(&body).map_err(map_transport_error)?;
        let raw = read_body(resp)?;
        parse_ai_response(&raw, texts.len())
    }

    /// 划词轻译：AI 引擎可额外返回术语简释，机翻引擎直接返回精准译文。
    pub fn translate_selection(
        &self,
        text: &str,
        context: &str,
    ) -> Result<SelectionTranslation, TranslateError> {
        let target_lang = self.settings.target_lang_code();
        let preset = AiPreset::from_wire(&self.settings.ai_preset);
        if self.settings.engine_kind() == EngineKind::Ai {
            if let Ok((url, model, key)) = self.ai_endpoint(preset) {
                let lang = target_lang_english_name(&target_lang);
                let system = format!(
                    "You translate selected passages in context. Target language: {lang}. \
Answer directly without slow reasoning. Return ONLY a JSON object with keys \
\"translation\" (string, contextual translation of the selection) and \
\"terms\" (array of {{\"term\": string, \"gloss\": string}} for necessary jargon only; may be empty)."
                );
                let user = format!(
                    "Selected text:\n{text}\n\nSurrounding context:\n{context}"
                );
                let payload = ai_payload(preset, &model, &system, &user)?;
                let body = serde_json::to_string(&payload)
                    .map_err(|e| TranslateError::Parse(e.to_string()))?;
                let agent = self.agent(&url);
                let mut req = agent
                    .post(&url)
                    .set("User-Agent", crate::capture::BROWSER_UA)
                    .set("Content-Type", "application/json");
                if !key.is_empty() {
                    req = req.set("Authorization", &format!("Bearer {key}"));
                }
                if let Ok(resp) = req.send_string(&body) {
                    if let Ok(raw) = read_body(resp) {
                        if let Ok(content) = parse_chat_content(&raw) {
                            if let Some(mut parsed) = parse_selection_json(&content) {
                                parsed.target_lang = target_lang.clone();
                                return Ok(parsed);
                            }
                            return Ok(SelectionTranslation {
                                target_lang,
                                translation: content.trim().to_string(),
                                terms: Vec::new(),
                            });
                        }
                    }
                }
                // AI 划词失败时回退普通单段翻译。
            }
        }
        let translated = self.translate_batch(&[text.to_string()])?;
        Ok(SelectionTranslation {
            target_lang,
            translation: translated.into_iter().next().unwrap_or_default(),
            terms: Vec::new(),
        })
    }
}

impl TranslationProvider for HttpProvider {
    fn translate_batch(&self, texts: &[String]) -> Result<Vec<String>, TranslateError> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        match self.settings.engine_kind() {
            EngineKind::Free => self.translate_free(texts),
            EngineKind::Deepl => self.translate_deepl(texts),
            EngineKind::Ai => self.translate_ai(texts),
        }
    }

    fn translate_batch_split(&self, texts: &[String]) -> Vec<Result<String, TranslateError>> {
        if texts.is_empty() {
            return Vec::new();
        }
        match self.settings.engine_kind() {
            EngineKind::Free => self.translate_free_split(texts),
            EngineKind::Deepl | EngineKind::Ai => {
                uniform_split_results(self.translate_batch(texts), texts.len())
            }
        }
    }
}

/// 测试连接：真实发一次最小请求，返回可展示的成功说明。
pub fn test_connection(
    settings: &TranslationSettings,
    secrets: &TranslationSecrets,
    endpoints: EngineEndpoints,
) -> Result<String, TranslateError> {
    let mut normalized = settings.clone();
    normalized.normalize();
    let provider = HttpProvider::with_endpoints(normalized.clone(), secrets.clone(), endpoints)
        .with_timeouts(Duration::from_secs(8), Duration::from_secs(15));
    let out = provider.translate_batch(&["Hello, world.".to_string()])?;
    let sample = out.first().cloned().unwrap_or_default();
    let detail = match normalized.engine_kind() {
        EngineKind::Free => {
            let channel = FreeChannel::from_wire(&normalized.free_channel);
            match channel {
                FreeChannel::Auto => "免费极速机翻（自动回退）".to_string(),
                FreeChannel::Microsoft => "微软翻译".to_string(),
                FreeChannel::Google => "Google 翻译".to_string(),
            }
        }
        EngineKind::Deepl => {
            let plan = DeeplPlan::from_wire(&normalized.deepl_plan);
            format!("DeepL {}", if plan == DeeplPlan::Pro { "Pro" } else { "Free" })
        }
        EngineKind::Ai => {
            let preset = AiPreset::from_wire(&normalized.ai_preset);
            format!("{} · {}", preset.label(), normalized.ai_model)
        }
    };
    Ok(format!("连接成功 · {detail} · {sample}"))
}

/// 免费通道重试延迟（毫秒）：200ms → 500ms → 1s，带 ±20% 抖动避免并发齐步重试。
fn free_retry_delay_ms(attempt: usize) -> u64 {
    let base = FREE_RETRY_DELAYS_MS[attempt.min(FREE_RETRY_DELAYS_MS.len() - 1)];
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let percent = 80 + (nanos % 41) as u64;
    (base * percent / 100).max(1)
}

/// 把整批翻译结果展开为逐段结果（成功同上，失败整批同因）。
fn uniform_split_results(
    result: Result<Vec<String>, TranslateError>,
    expected: usize,
) -> Vec<Result<String, TranslateError>> {
    match result {
        Ok(out) if out.len() == expected => out.into_iter().map(Ok).collect(),
        Ok(out) => {
            let err = TranslateError::Parse(format!(
                "译文数量不匹配：期望 {expected}，实际 {}",
                out.len()
            ));
            (0..expected).map(|_| Err(err.clone())).collect()
        }
        Err(err) => (0..expected).map(|_| Err(err.clone())).collect(),
    }
}

/// Auto 模式下 Google 失败段回退微软也失败时，合并两条通道原因便于诊断。
fn merge_auto_errors(
    results: &mut [Result<String, TranslateError>],
    failed_indices: &[usize],
    ms_err: &TranslateError,
) {
    for &slot in failed_indices {
        let msg = match &results[slot] {
            Err(google_err) => {
                format!("Google 通道失败（{google_err}）；微软通道失败（{ms_err}）")
            }
            Ok(_) => continue,
        };
        results[slot] = Err(TranslateError::Network(msg));
    }
}

/// 免费通道失败日志行（纯函数，便于断言脱敏结果）：单行化 + 统一脱敏（Key / URL query）。
fn free_failure_log_line(summary: &TranslateError, secrets: &[String]) -> String {
    let raw = format!("免费翻译通道失败：{summary}").replace(['\n', '\r'], " ");
    super::redact_text(&raw, secrets)
}

/// ureq Transport 错误的安全中文类别：不输出 URL（避免 Google `q=` 正文进错误/日志）。
fn transport_kind_label(kind: ureq::ErrorKind) -> &'static str {
    use ureq::ErrorKind;
    match kind {
        ErrorKind::Dns => "域名解析失败",
        ErrorKind::ConnectionFailed => "连接失败",
        ErrorKind::Io => "网络连接中断或超时",
        ErrorKind::TooManyRedirects => "重定向次数过多",
        ErrorKind::BadStatus => "响应状态行异常",
        ErrorKind::BadHeader => "响应头异常",
        ErrorKind::InvalidUrl => "请求地址无效",
        ErrorKind::UnknownScheme => "不支持的协议",
        ErrorKind::InsecureRequestHttpsOnly => "仅允许 HTTPS 请求",
        ErrorKind::InvalidProxyUrl => "代理地址无效",
        ErrorKind::ProxyConnect => "代理连接失败",
        ErrorKind::ProxyUnauthorized => "代理鉴权失败",
        ErrorKind::HTTP => "HTTP 状态异常",
    }
}

/// 仅保留可诊断的简短原因（不经 `Transport::Display`，避免把完整 URL/query 带出）。
fn sanitize_transport_detail(message: &str) -> String {
    let single_line = message.replace(['\n', '\r'], " ");
    let redacted = super::redact_text(single_line.trim(), &[]);
    redacted.chars().take(160).collect()
}

fn map_transport_error(error: ureq::Error) -> TranslateError {
    match error {
        ureq::Error::Status(code, response) => {
            let body = read_body(response).unwrap_or_default();
            let snippet: String = body.chars().take(240).collect();
            let snippet = super::redact_text(&snippet, &[]);
            if code == 401 || code == 403 {
                TranslateError::Auth(format!("HTTP {code} {snippet}"))
            } else {
                TranslateError::Http(code, snippet)
            }
        }
        ureq::Error::Transport(transport) => {
            let kind = transport_kind_label(transport.kind());
            let detail = transport
                .message()
                .map(sanitize_transport_detail)
                .filter(|value| !value.is_empty());
            let message = match detail {
                Some(detail) => format!("{kind}（{detail}）"),
                None => kind.to_string(),
            };
            TranslateError::Network(message)
        }
    }
}

/// 响应体上限：避免异常/恶意端点返回超大响应拖垮内存。
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

fn read_body(response: ureq::Response) -> Result<String, TranslateError> {
    if let Some(len) = response
        .header("Content-Length")
        .and_then(|v| v.trim().parse::<u64>().ok())
    {
        if len > MAX_RESPONSE_BYTES as u64 {
            return Err(TranslateError::Parse(format!(
                "响应体过大（{len} 字节，上限 {MAX_RESPONSE_BYTES} 字节）"
            )));
        }
    }
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_RESPONSE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| TranslateError::Network(format!("读取响应失败：{e}")))?;
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err(TranslateError::Parse(format!(
            "响应体超过上限（{MAX_RESPONSE_BYTES} 字节）"
        )));
    }
    String::from_utf8(bytes)
        .map_err(|e| TranslateError::Parse(format!("响应不是有效 UTF-8：{e}")))
}

fn validate_ai_base_url(base: &str, preset: AiPreset) -> Result<(), TranslateError> {
    let parsed = url::Url::parse(base)
        .map_err(|e| TranslateError::Config(format!("AI Base URL 无效：{e}")))?;
    match parsed.scheme() {
        "https" => Ok(()),
        "http" => {
            let host = parsed.host_str().unwrap_or("");
            let local = matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]");
            if local || matches!(preset, AiPreset::Ollama | AiPreset::Custom) {
                Ok(())
            } else {
                Err(TranslateError::Config(
                    "AI Base URL 必须使用 HTTPS（本地 Ollama 与自定义预设除外）".to_string(),
                ))
            }
        }
        other => Err(TranslateError::Config(format!(
            "AI Base URL 不支持 {other} 协议（仅支持 http/https）"
        ))),
    }
}

fn looks_like_slow_thinking_model(model: &str) -> bool {
    let m = model.trim().to_ascii_lowercase();
    m.contains("reasoner")
        || m.contains("thinking")
        || m.contains("deepseek-r1")
        || m.contains("qwq")
        || m.starts_with("o1")
        || m.starts_with("o3")
        || m.starts_with("o4")
        || m.starts_with("gpt-5")
        || m.contains("gemini-2.5")
}

/// 构造 AI 请求体并按服务商强制关闭慢思考（不兼容关闭字段的预设拒绝思考模型）。
fn ai_payload(
    preset: AiPreset,
    model: &str,
    system: &str,
    user: &str,
) -> Result<serde_json::Value, TranslateError> {
    let mut payload = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user}
        ],
        "temperature": 0.2,
        "stream": false
    });
    let Some(obj) = payload.as_object_mut() else {
        return Ok(payload);
    };
    match preset {
        AiPreset::DeepSeek => {
            if looks_like_slow_thinking_model(model) {
                return Err(TranslateError::Config(format!(
                    "模型 {model} 为慢思考模型，请使用 deepseek-chat 等非思考极速模型"
                )));
            }
            obj.insert("thinking".to_string(), serde_json::json!({"type": "disabled"}));
        }
        AiPreset::SiliconFlow => {
            obj.insert("enable_thinking".to_string(), serde_json::json!(false));
        }
        AiPreset::Ollama => {
            obj.insert("think".to_string(), serde_json::json!(false));
            obj.insert("enable_thinking".to_string(), serde_json::json!(false));
        }
        AiPreset::OpenRouter => {
            obj.insert("reasoning".to_string(), serde_json::json!({"enabled": false}));
        }
        AiPreset::OpenAi | AiPreset::Gemini | AiPreset::Custom => {
            if looks_like_slow_thinking_model(model) {
                return Err(TranslateError::Config(format!(
                    "模型 {model} 为慢思考模型，请选择非思考极速模型"
                )));
            }
        }
    }
    Ok(payload)
}

fn microsoft_lang(code: &str) -> &'static str {
    match normalize_target_lang(code).as_str() {
        "zh-TW" => "zh-Hant",
        "en" => "en",
        "ja" => "ja",
        "ko" => "ko",
        _ => "zh-Hans",
    }
}

fn google_lang(code: &str) -> &'static str {
    match normalize_target_lang(code).as_str() {
        "zh-TW" => "zh-TW",
        "en" => "en",
        "ja" => "ja",
        "ko" => "ko",
        _ => "zh-CN",
    }
}

fn deepl_lang(code: &str) -> &'static str {
    match normalize_target_lang(code).as_str() {
        "zh-TW" => "ZH-HANT",
        "en" => "EN",
        "ja" => "JA",
        "ko" => "KO",
        _ => "ZH-HANS",
    }
}

fn parse_microsoft_response(raw: &str, expected: usize) -> Result<Vec<String>, TranslateError> {
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| TranslateError::Parse(format!("微软响应：{e}")))?;
    let arr = value
        .as_array()
        .ok_or_else(|| TranslateError::Parse("微软响应不是数组".to_string()))?;
    if arr.len() != expected {
        return Err(TranslateError::Parse(format!(
            "微软译文数量不匹配：期望 {expected}，实际 {}",
            arr.len()
        )));
    }
    arr.iter()
        .map(|item| {
            item.get("translations")
                .and_then(|t| t.as_array())
                .and_then(|t| t.first())
                .and_then(|t| t.get("text"))
                .and_then(|t| t.as_str())
                .map(str::to_string)
                .ok_or_else(|| TranslateError::Parse("微软响应缺少 translations[0].text".to_string()))
        })
        .collect()
}


/// 全文翻译 AI system prompt：明确要求保留 Markdown 行内/链接/公式结构与占位符。
pub(crate) fn translation_system_prompt(lang: &str, count: usize) -> String {
    format!(
        "You are a fast translation engine. Translate each input segment into {lang}. \
Do not explain and do not think step by step. Preserve Markdown inline structure exactly: \
keep links [label](url), images, **bold**, *italic*, inline code, and math syntax; translate only \
human-readable text, never URLs or code. Preserve protected placeholders like \u{E000}0\u{E001} and \u{E000}/l0\u{E001} exactly. \
Return ONLY a JSON array of strings with exactly {count} elements in the same order."
    )
}

fn parse_google_response(raw: &str) -> Result<String, TranslateError> {
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| TranslateError::Parse(format!("Google 响应：{e}")))?;
    let segments = value
        .get(0)
        .and_then(|v| v.as_array())
        .ok_or_else(|| TranslateError::Parse("Google 响应缺少片段数组".to_string()))?;
    let mut out = String::new();
    for seg in segments {
        if let Some(text) = seg.get(0).and_then(|v| v.as_str()) {
            out.push_str(text);
        }
    }
    if out.is_empty() && !segments.is_empty() {
        return Err(TranslateError::Parse("Google 译文为空".to_string()));
    }
    Ok(out)
}

fn parse_deepl_response(raw: &str, expected: usize) -> Result<Vec<String>, TranslateError> {
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| TranslateError::Parse(format!("DeepL 响应：{e}")))?;
    let arr = value
        .get("translations")
        .and_then(|v| v.as_array())
        .ok_or_else(|| TranslateError::Parse("DeepL 响应缺少 translations".to_string()))?;
    if arr.len() != expected {
        return Err(TranslateError::Parse(format!(
            "DeepL 译文数量不匹配：期望 {expected}，实际 {}",
            arr.len()
        )));
    }
    arr.iter()
        .map(|item| {
            item.get("text")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .ok_or_else(|| TranslateError::Parse("DeepL 响应缺少 text".to_string()))
        })
        .collect()
}

fn parse_chat_content(raw: &str) -> Result<String, TranslateError> {
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| TranslateError::Parse(format!("AI 响应：{e}")))?;
    value
        .pointer("/choices/0/message/content")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| TranslateError::Parse("AI 响应缺少 choices[0].message.content".to_string()))
}

fn parse_ai_response(raw: &str, expected: usize) -> Result<Vec<String>, TranslateError> {
    let content = parse_chat_content(raw)?;
    let trimmed = content.trim();
    // 优先解析 JSON 数组（允许被 ```json 代码围栏包裹）。
    let unwrapped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(|s| s.trim().trim_end_matches("```").trim())
        .unwrap_or(trimmed);
    if let Ok(arr) = serde_json::from_str::<Vec<String>>(unwrapped) {
        if arr.len() == expected {
            return Ok(arr);
        }
        return Err(TranslateError::Parse(format!(
            "AI 译文数量不匹配：期望 {expected}，实际 {}",
            arr.len()
        )));
    }
    if let (Some(start), Some(end)) = (unwrapped.find('['), unwrapped.rfind(']')) {
        if end > start {
            if let Ok(arr) = serde_json::from_str::<Vec<String>>(&unwrapped[start..=end]) {
                if arr.len() == expected {
                    return Ok(arr);
                }
                return Err(TranslateError::Parse(format!(
                    "AI 译文数量不匹配：期望 {expected}，实际 {}",
                    arr.len()
                )));
            }
        }
    }
    // 回退：逐行解析（去掉 1. / - 前缀）。
    let lines: Vec<String> = unwrapped
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(strip_list_prefix)
        .collect();
    if lines.len() == expected {
        return Ok(lines);
    }
    Err(TranslateError::Parse(format!(
        "AI 响应不是 JSON 数组且行数不匹配（期望 {expected}，实际 {}）",
        lines.len()
    )))
}

fn strip_list_prefix(line: &str) -> String {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix("- ").unwrap_or(trimmed);
    let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let after = &rest[digits..];
        if let Some(after) = after.strip_prefix(". ").or_else(|| after.strip_prefix(") ")) {
            return after.trim().to_string();
        }
    }
    trimmed.trim_matches('"').to_string()
}

fn parse_selection_json(content: &str) -> Option<SelectionTranslation> {
    let trimmed = content.trim();
    let unwrapped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(|s| s.trim().trim_end_matches("```").trim())
        .unwrap_or(trimmed);
    let start = unwrapped.find('{')?;
    let end = unwrapped.rfind('}')?;
    if end <= start {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(&unwrapped[start..=end]).ok()?;
    let translation = value.get("translation")?.as_str()?.trim().to_string();
    let terms = value
        .get("terms")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let term = item.get("term")?.as_str()?.trim().to_string();
                    let gloss = item.get("gloss")?.as_str()?.trim().to_string();
                    (!term.is_empty() && !gloss.is_empty()).then_some(TermGloss { term, gloss })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(SelectionTranslation {
        target_lang: String::new(),
        translation,
        terms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    /// 本地故障服务器：`drop_immediately` 立即断开连接（制造 Transport 错误），
    /// 否则挂起不回包（制造读超时）。
    struct FaultServer {
        url: String,
        stop: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl FaultServer {
        fn start(drop_immediately: bool) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let addr = listener.local_addr().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_thread = stop.clone();
            let handle = std::thread::spawn(move || {
                let mut held: Vec<TcpStream> = Vec::new();
                while !stop_thread.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if drop_immediately {
                                drop(stream);
                            } else {
                                held.push(stream);
                            }
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
                drop(held);
            });
            Self {
                url: format!("http://{addr}"),
                stop,
                handle: Some(handle),
            }
        }
    }

    impl Drop for FaultServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn fault_endpoints(url: &str) -> EngineEndpoints {
        EngineEndpoints {
            free_ms_auth: format!("{url}/ms/auth"),
            free_ms_translate: format!("{url}/ms/translate"),
            free_google: format!("{url}/google"),
            deepl_free: format!("{url}/deepl/free"),
            deepl_pro: format!("{url}/deepl/pro"),
        }
    }

    #[test]
    fn transport_failure_never_leaks_paragraph_query_in_error_or_log() {
        const SECRET: &str = "SECRET_PARAGRAPH_ZTX";
        let secrets = {
            let mut s = TranslationSecrets::default();
            s.deepl_key = "deepl-fake-key-for-test".into();
            s.set_ai_key(AiPreset::DeepSeek, "test-secret-key-value-xyz".into());
            s
        };
        for drop_immediately in [true, false] {
            let server = FaultServer::start(drop_immediately);
            let mut settings = TranslationSettings::default();
            settings.engine = "free".into();
            settings.free_channel = "google".into();
            let provider = HttpProvider::with_endpoints(
                settings,
                secrets.clone(),
                fault_endpoints(&server.url),
            )
            .with_timeouts(Duration::from_millis(150), Duration::from_millis(200));
            let err = provider
                .translate_batch(&[format!("{SECRET} 这是一段需要翻译的正文")])
                .unwrap_err();
            let display = err.to_string();
            assert!(
                display.contains("网络错误"),
                "错误仍须可诊断：{display}"
            );
            assert!(
                display.contains("连接") || display.contains("超时"),
                "错误应保留连接失败/超时语义：{display}"
            );
            for leaked in [SECRET, "q=", "client=gtx", "translate_a/single?"] {
                assert!(
                    !display.contains(leaked),
                    "错误消息不得泄漏 {leaked:?}：{display}"
                );
            }
            let log = free_failure_log_line(&err, &secrets.all_values());
            assert!(log.starts_with("免费翻译通道失败："), "{log}");
            for leaked in [SECRET, "q=", "client=gtx", "deepl-fake-key-for-test", "test-secret-key-value-xyz"] {
                assert!(
                    !log.contains(leaked),
                    "脱敏日志不得泄漏 {leaked:?}：{log}"
                );
            }
        }
    }

    #[test]
    fn redact_text_strips_url_query_fallback_from_legacy_display() {
        let raw = "免费翻译通道失败：https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl=zh-CN&q=LEGACY_BODY_ZTX: Connection Failed";
        let redacted = super::super::redact_text(raw, &[]);
        assert!(!redacted.contains("LEGACY_BODY_ZTX"), "{redacted}");
        assert!(!redacted.contains("q="), "{redacted}");
        assert!(!redacted.contains("client=gtx"), "{redacted}");
        assert!(redacted.contains("translate.googleapis.com/translate_a/single"), "{redacted}");
        let bare = super::super::redact_text("q=BARE_SECRET_ZTX&tl=zh-CN", &[]);
        assert!(!bare.contains("BARE_SECRET_ZTX"), "{bare}");
        assert!(!bare.contains("q="), "{bare}");
    }
    #[test]
    fn ai_system_prompt_requires_markdown_links_and_placeholder_preservation() {
        let prompt = translation_system_prompt("Simplified Chinese", 3);
        assert!(prompt.contains("Preserve Markdown inline structure"));
        assert!(prompt.contains("links [label](url)"));
        assert!(prompt.contains("images"));
        assert!(prompt.contains("placeholders"));
        assert!(prompt.contains("exactly 3 elements"));
    }

    #[test]
    fn google_long_text_is_split_into_bounded_get_requests() {
        use std::sync::atomic::AtomicUsize;
        // 复用内置迷你服务器：每次 GET 都返回成功，记录请求行长度。
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_c = stop.clone();
        let lengths = Arc::new(std::sync::Mutex::new(Vec::<usize>::new()));
        let lengths_c = lengths.clone();
        let handle = std::thread::spawn(move || {
            while !stop_c.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        use std::io::{Read, Write};
                        let _ = stream.set_nonblocking(false);
                        let mut buf = [0u8; 8192];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]).to_string();
                        let path = req.lines().next().unwrap_or("").split_whitespace().nth(1).unwrap_or("").to_string();
                        lengths_c.lock().unwrap().push(path.len());
                        let body = r#"[[["长文分片译文","x",null,null,10]],null,"en"]"#;
                        let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        let url = format!("http://{addr}");
        let endpoints = EngineEndpoints {
            free_ms_auth: format!("{url}/ms/auth"),
            free_ms_translate: format!("{url}/ms/translate"),
            free_google: format!("{url}/google"),
            deepl_free: format!("{url}/deepl/free"),
            deepl_pro: format!("{url}/deepl/pro"),
        };
        let mut settings = TranslationSettings::default();
        settings.engine = "free".into();
        settings.free_channel = "google".into();
        let provider = HttpProvider::with_endpoints(settings, TranslationSecrets::default(), endpoints)
            .with_timeouts(Duration::from_millis(500), Duration::from_millis(800));
        let long = "A long paragraph sentence that should split into multiple GET requests. ".repeat(40);
        let out = provider.translate_batch(&[long]).unwrap();
        assert!(!out.is_empty());
        let lens = lengths.lock().unwrap().clone();
        assert!(lens.len() > 1, "long text must be split into multiple Google GET requests: {lens:?}");
        assert!(lens.iter().all(|len| *len <= 2000), "each GET request URL/query stays bounded: {lens:?}");
        stop.store(true, Ordering::Relaxed);
        let _ = handle.join();
        let _ = AtomicUsize::new(0);
    }

}
