//! 三档极速翻译引擎的纯 Rust HTTP 实现（ureq，Windows / macOS 行为一致）。
//!
//! - 免费极速机翻：微软 Edge 翻译通道优先，失败自动回退 Google 免费通道；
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

/// 真实 HTTP 翻译提供方。
pub struct HttpProvider {
    settings: TranslationSettings,
    secrets: TranslationSecrets,
    endpoints: EngineEndpoints,
    connect_timeout: Duration,
    read_timeout: Duration,
    /// 微软免费通道鉴权令牌缓存（约 8 分钟内跨批次复用，避免每批重复取令牌）。
    ms_token: Mutex<Option<(String, Instant)>>,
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
            ms_token: Mutex::new(None),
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
        match channel {
            FreeChannel::Microsoft => self.translate_microsoft(texts),
            FreeChannel::Google => self.translate_google(texts),
            FreeChannel::Auto => match self.translate_microsoft(texts) {
                Ok(out) => Ok(out),
                Err(ms_err) => match self.translate_google(texts) {
                    Ok(out) => Ok(out),
                    Err(google_err) => Err(TranslateError::Network(format!(
                        "微软通道失败（{ms_err}）；Google 通道失败（{google_err}）"
                    ))),
                },
            },
        }
    }

    fn microsoft_token(&self) -> Result<String, TranslateError> {
        if let Ok(guard) = self.ms_token.lock() {
            if let Some((token, fetched_at)) = guard.as_ref() {
                if !token.is_empty() && fetched_at.elapsed() < Duration::from_secs(8 * 60) {
                    return Ok(token.clone());
                }
            }
        }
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
        if let Ok(mut guard) = self.ms_token.lock() {
            *guard = Some((token.clone(), Instant::now()));
        }
        Ok(token)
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
        let resp = agent
            .post(&url)
            .set("User-Agent", crate::capture::BROWSER_UA)
            .set("Authorization", &format!("Bearer {token}"))
            .set("Content-Type", "application/json")
            .send_string(&body)
            .map_err(map_transport_error)?;
        let raw = read_body(resp)?;
        parse_microsoft_response(&raw, texts.len())
    }

    fn translate_google(&self, texts: &[String]) -> Result<Vec<String>, TranslateError> {
        let tl = google_lang(&self.settings.target_lang_code());
        let agent = self.agent(&self.endpoints.free_google);
        let mut out = Vec::with_capacity(texts.len());
        for text in texts {
            let mut serializer = url::form_urlencoded::Serializer::new(String::new());
            serializer
                .append_pair("client", "gtx")
                .append_pair("sl", "auto")
                .append_pair("tl", tl)
                .append_pair("dt", "t")
                .append_pair("q", text);
            let url = format!("{}?{}", self.endpoints.free_google, serializer.finish());
            let resp = agent
                .get(&url)
                .set("User-Agent", crate::capture::BROWSER_UA)
                .call()
                .map_err(map_transport_error)?;
            let raw = read_body(resp)?;
            out.push(parse_google_response(&raw)?);
        }
        Ok(out)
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
        let system = format!(
            "You are a fast translation engine. Translate each numbered input segment into {lang}. \
Do not explain and do not think step by step. Preserve inline code placeholders like \u{E000}0\u{E001} exactly. \
Return ONLY a JSON array of strings with exactly {} elements in the same order.",
            texts.len()
        );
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

fn map_transport_error(error: ureq::Error) -> TranslateError {
    match error {
        ureq::Error::Status(code, response) => {
            let body = read_body(response).unwrap_or_default();
            let snippet: String = body.chars().take(240).collect();
            if code == 401 || code == 403 {
                TranslateError::Auth(format!("HTTP {code} {snippet}"))
            } else {
                TranslateError::Http(code, snippet)
            }
        }
        ureq::Error::Transport(transport) => {
            TranslateError::Network(transport.to_string())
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
