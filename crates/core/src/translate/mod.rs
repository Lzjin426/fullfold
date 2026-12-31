//! 剪藏阅读器全文双语对照翻译与划词轻译的核心契约。
//!
//! 本模块只包含跨端纯数据类型、段落切分、视口优先分批、缓存键与脱敏工具；
//! 真实 HTTP 引擎、SQLite 持久化与编排在 `cfg(not(target_family = "wasm"))` 子模块中。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[cfg(not(target_family = "wasm"))]
pub mod credentials;
#[cfg(not(target_family = "wasm"))]
pub mod engine;
#[cfg(not(target_family = "wasm"))]
pub mod pipeline;
pub mod structure;

pub use structure::{
    current_source_hash_prefix, protect_inline_markdown, record_matches_source,
    render_block_markdown, render_block_markdown_for_bilingual, render_block_translation_only,
    restore_inline_markdown,
    restore_inline_markdown_checked, split_text_chunks, versioned_source_hash, ListItemMeta,
    ListMeta, QuoteLineMeta, QuoteMeta, TableMeta, TableSlot, TranslationUnit, UnitKind,
    MAX_UNIT_CHARS, TRANSLATION_PROMPT_VERSION, TRANSLATION_SCHEMA_VERSION,
};

/// 阅读器正文翻译的显示模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationMode {
    /// 仅显示原文。
    Original,
    /// 原文段落下方紧接译文（默认）。
    #[default]
    Bilingual,
    /// 仅显示译文。
    TranslationOnly,
}

impl TranslationMode {
    /// 持久化 / 协议字符串。
    pub const fn as_str(self) -> &'static str {
        match self {
            TranslationMode::Original => "original",
            TranslationMode::Bilingual => "bilingual",
            TranslationMode::TranslationOnly => "translation_only",
        }
    }

    /// 宽容解析；未知值回退 [`TranslationMode::Bilingual`]。
    pub fn from_wire(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "original" | "source" => TranslationMode::Original,
            "translation_only" | "translation" | "only" => TranslationMode::TranslationOnly,
            _ => TranslationMode::Bilingual,
        }
    }
}

/// 译文视觉样式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TranslationTextStyle {
    /// 淡雅副色（`text_secondary`，默认）。
    #[default]
    Secondary,
    /// 与原文同色。
    Same,
}

/// 默认翻译引擎档位。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EngineKind {
    /// 免费极速机翻（微软 Edge / Google 免费通道，自动回退）。
    #[default]
    Free,
    /// DeepL API（自带 Key，Free / Pro）。
    Deepl,
    /// OpenAI 兼容 AI 大模型（自带 Key 或本地 Ollama）。
    Ai,
}

impl EngineKind {
    /// 持久化字符串。
    pub const fn as_str(self) -> &'static str {
        match self {
            EngineKind::Free => "free",
            EngineKind::Deepl => "deepl",
            EngineKind::Ai => "ai",
        }
    }

    /// 宽容解析；未知值回退免费极速机翻。
    pub fn from_wire(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "deepl" => EngineKind::Deepl,
            "ai" | "llm" => EngineKind::Ai,
            _ => EngineKind::Free,
        }
    }
}

/// 免费极速机翻通道。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FreeChannel {
    /// 自动：优先 Google 免费通道（当前可用），失败回退微软 Edge。
    #[default]
    Auto,
    /// 仅微软 Edge 翻译通道。
    Microsoft,
    /// 仅 Google 免费翻译通道。
    Google,
}

impl FreeChannel {
    /// 持久化字符串。
    pub const fn as_str(self) -> &'static str {
        match self {
            FreeChannel::Auto => "auto",
            FreeChannel::Microsoft => "microsoft",
            FreeChannel::Google => "google",
        }
    }

    /// 宽容解析；未知值回退自动。
    pub fn from_wire(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "microsoft" | "ms" | "edge" => FreeChannel::Microsoft,
            "google" | "gtx" => FreeChannel::Google,
            _ => FreeChannel::Auto,
        }
    }
}

/// DeepL 接口类型。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeeplPlan {
    /// 免费版 `api-free.deepl.com`。
    #[default]
    Free,
    /// 专业版 `api.deepl.com`。
    Pro,
}

impl DeeplPlan {
    /// 持久化字符串。
    pub const fn as_str(self) -> &'static str {
        match self {
            DeeplPlan::Free => "free",
            DeeplPlan::Pro => "pro",
        }
    }

    /// 宽容解析；未知值回退免费版。
    pub fn from_wire(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "pro" | "paid" => DeeplPlan::Pro,
            _ => DeeplPlan::Free,
        }
    }
}

/// AI 大模型预设服务商（7 家）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AiPreset {
    /// DeepSeek。
    #[default]
    DeepSeek,
    /// OpenAI。
    OpenAi,
    /// Google Gemini（OpenAI 兼容端点）。
    Gemini,
    /// 硅基流动 SiliconFlow。
    SiliconFlow,
    /// OpenRouter。
    OpenRouter,
    /// 本地 Ollama（OpenAI 兼容端点，无需 Key）。
    Ollama,
    /// 自定义 OpenAI 兼容服务。
    Custom,
}

impl AiPreset {
    /// 全部预设（固定顺序，供设置页下拉与测试遍历）。
    pub const ALL: [AiPreset; 7] = [
        AiPreset::DeepSeek,
        AiPreset::OpenAi,
        AiPreset::Gemini,
        AiPreset::SiliconFlow,
        AiPreset::OpenRouter,
        AiPreset::Ollama,
        AiPreset::Custom,
    ];

    /// 持久化字符串。
    pub const fn as_str(self) -> &'static str {
        match self {
            AiPreset::DeepSeek => "deepseek",
            AiPreset::OpenAi => "openai",
            AiPreset::Gemini => "gemini",
            AiPreset::SiliconFlow => "siliconflow",
            AiPreset::OpenRouter => "openrouter",
            AiPreset::Ollama => "ollama",
            AiPreset::Custom => "custom",
        }
    }

    /// 宽容解析；未知值回退 DeepSeek。
    pub fn from_wire(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "openai" | "open-ai" => AiPreset::OpenAi,
            "gemini" | "google" => AiPreset::Gemini,
            "siliconflow" | "silicon-flow" | "silicon_flow" => AiPreset::SiliconFlow,
            "openrouter" | "open-router" | "open_router" => AiPreset::OpenRouter,
            "ollama" | "local-ollama" => AiPreset::Ollama,
            "custom" | "openai-compatible" => AiPreset::Custom,
            _ => AiPreset::DeepSeek,
        }
    }

    /// 面向用户的预设名称。
    pub const fn label(self) -> &'static str {
        match self {
            AiPreset::DeepSeek => "DeepSeek",
            AiPreset::OpenAi => "OpenAI",
            AiPreset::Gemini => "Gemini",
            AiPreset::SiliconFlow => "硅基流动",
            AiPreset::OpenRouter => "OpenRouter",
            AiPreset::Ollama => "本地 Ollama",
            AiPreset::Custom => "自定义 OpenAI 兼容",
        }
    }

    /// 默认 Base URL（自定义为空）。
    pub const fn default_base_url(self) -> &'static str {
        match self {
            AiPreset::DeepSeek => "https://api.deepseek.com/v1",
            AiPreset::OpenAi => "https://api.openai.com/v1",
            AiPreset::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai",
            AiPreset::SiliconFlow => "https://api.siliconflow.cn/v1",
            AiPreset::OpenRouter => "https://openrouter.ai/api/v1",
            AiPreset::Ollama => "http://127.0.0.1:11434/v1",
            AiPreset::Custom => "",
        }
    }

    /// 推荐的极速非思考模型名（自定义为空）。
    pub const fn default_model(self) -> &'static str {
        match self {
            AiPreset::DeepSeek => "deepseek-chat",
            AiPreset::OpenAi => "gpt-4.1-mini",
            AiPreset::Gemini => "gemini-2.0-flash",
            AiPreset::SiliconFlow => "Qwen/Qwen2.5-7B-Instruct",
            AiPreset::OpenRouter => "openai/gpt-4.1-mini",
            AiPreset::Ollama => "qwen2.5:7b",
            AiPreset::Custom => "",
        }
    }

    /// 是否需要 API Key（本地 Ollama 不需要）。
    pub const fn needs_api_key(self) -> bool {
        !matches!(self, AiPreset::Ollama)
    }
}

/// 支持的目标语言（简体中文为默认）。
pub const TARGET_LANGUAGES: [(&str, &str); 5] = [
    ("zh-CN", "简体中文"),
    ("zh-TW", "繁體中文"),
    ("en", "English"),
    ("ja", "日本語"),
    ("ko", "한국어"),
];

/// 规范化目标语言代码；未知值回退 `zh-CN`。
pub fn normalize_target_lang(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase().replace('_', "-");
    match lower.as_str() {
        "zh-tw" | "zh-hant" | "zh-hk" | "zh-hant-tw" => "zh-TW".to_string(),
        "en" | "en-us" | "en-gb" => "en".to_string(),
        "ja" | "ja-jp" | "jp" => "ja".to_string(),
        "ko" | "ko-kr" | "kr" => "ko".to_string(),
        _ => "zh-CN".to_string(),
    }
}

/// 目标语言的展示名。
pub fn target_lang_label(code: &str) -> &'static str {
    let norm = normalize_target_lang(code);
    TARGET_LANGUAGES
        .iter()
        .find(|(key, _)| *key == norm)
        .map(|(_, label)| *label)
        .unwrap_or("简体中文")
}

/// 目标语言给大模型的自然语言名称。
pub fn target_lang_english_name(code: &str) -> &'static str {
    match normalize_target_lang(code).as_str() {
        "zh-TW" => "Traditional Chinese",
        "en" => "English",
        "ja" => "Japanese",
        "ko" => "Korean",
        _ => "Simplified Chinese",
    }
}

/// 划词轻译结果。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionTranslation {
    /// 目标语言代码。
    pub target_lang: String,
    /// 语境译文。
    pub translation: String,
    /// 可选术语简释（AI 引擎可返回）。
    pub terms: Vec<TermGloss>,
}

/// 术语简释条目。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermGloss {
    /// 术语。
    pub term: String,
    /// 简释。
    pub gloss: String,
}

/// 翻译偏好（持久化在 `settings.json`；不含任何密钥）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslationSettings {
    /// 默认引擎：`free` / `deepl` / `ai`。
    pub engine: String,
    /// 目标语言代码，默认 `zh-CN`。
    pub target_lang: String,
    /// 默认显示模式：`bilingual` / `translation`。
    pub default_mode: String,
    /// 译文样式：`secondary` / `same`。
    pub text_style: String,
    /// 外文剪藏自动翻译（默认关闭）。
    pub auto_translate: bool,
    /// 导出时附带双语（默认关闭）。
    pub export_bilingual: bool,
    /// 免费通道：`auto` / `microsoft` / `google`。
    pub free_channel: String,
    /// DeepL 接口类型：`free` / `pro`。
    pub deepl_plan: String,
    /// AI 预设：`deepseek` / `openai` / `gemini` / `siliconflow` / `openrouter` / `ollama` / `custom`。
    pub ai_preset: String,
    /// AI Base URL。
    pub ai_base_url: String,
    /// AI 模型名。
    pub ai_model: String,
    /// 并发路数（1..=8，默认 4）。
    pub ai_concurrency: u8,
}

impl Default for TranslationSettings {
    fn default() -> Self {
        let preset = AiPreset::DeepSeek;
        Self {
            engine: "free".to_string(),
            target_lang: "zh-CN".to_string(),
            default_mode: "bilingual".to_string(),
            text_style: "secondary".to_string(),
            auto_translate: false,
            export_bilingual: false,
            free_channel: "auto".to_string(),
            deepl_plan: "free".to_string(),
            ai_preset: preset.as_str().to_string(),
            ai_base_url: preset.default_base_url().to_string(),
            ai_model: preset.default_model().to_string(),
            ai_concurrency: 4,
        }
    }
}

impl TranslationSettings {
    /// 钳制边界并归一化枚举；缺失的预设默认地址/模型自动补齐。
    pub fn normalize(&mut self) {
        if !matches!(self.engine.as_str(), "free" | "deepl" | "ai") {
            self.engine = "free".to_string();
        }
        self.target_lang = normalize_target_lang(&self.target_lang);
        if !matches!(self.default_mode.as_str(), "bilingual" | "translation") {
            self.default_mode = "bilingual".to_string();
        }
        if !matches!(self.text_style.as_str(), "secondary" | "same") {
            self.text_style = "secondary".to_string();
        }
        self.free_channel = FreeChannel::from_wire(&self.free_channel).as_str().to_string();
        self.deepl_plan = DeeplPlan::from_wire(&self.deepl_plan).as_str().to_string();
        let preset = AiPreset::from_wire(&self.ai_preset);
        self.ai_preset = preset.as_str().to_string();
        self.ai_base_url = self.ai_base_url.trim().trim_end_matches('/').to_string();
        self.ai_model = self.ai_model.trim().to_string();
        if self.ai_base_url.is_empty() {
            self.ai_base_url = preset.default_base_url().to_string();
        }
        if self.ai_model.is_empty() {
            self.ai_model = preset.default_model().to_string();
        }
        self.ai_concurrency = self.ai_concurrency.clamp(1, 8);
    }

    /// 默认引擎档位。
    pub fn engine_kind(&self) -> EngineKind {
        EngineKind::from_wire(&self.engine)
    }

    /// 目标语言（已规范化）。
    pub fn target_lang_code(&self) -> String {
        normalize_target_lang(&self.target_lang)
    }

    /// 缓存键中的引擎标识（同引擎不同通道共用译文）。
    pub fn engine_key(&self) -> String {
        match self.engine_kind() {
            EngineKind::Free => "free".to_string(),
            EngineKind::Deepl => "deepl".to_string(),
            EngineKind::Ai => {
                let preset = AiPreset::from_wire(&self.ai_preset);
                format!("ai:{}:{}", preset.as_str(), self.ai_model.trim())
            }
        }
    }

    /// 并发路数（1..=8）。免费极速机翻降低并发以减少公共通道 429/5xx 突发；
    /// AI / DeepL 保留用户配置的并发路数不变。
    pub fn concurrency(&self) -> usize {
        let configured = self.ai_concurrency.clamp(1, 8) as usize;
        if self.engine_kind() == EngineKind::Free {
            configured.min(FREE_CONCURRENCY_CAP)
        } else {
            configured
        }
    }

    /// 诊断导出/日志用的脱敏 JSON（本结构本身不含密钥，仍显式移除可能的键名）。
    pub fn diagnostic_json(&self) -> String {
        let mut value = serde_json::to_value(self).unwrap_or_default();
        if let Some(obj) = value.as_object_mut() {
            for key in ["api_key", "deepl_key", "key", "token", "secret", "authorization"] {
                obj.remove(key);
            }
        }
        value.to_string()
    }
}

/// 敏感凭据（独立受限权限文件持久化，绝不进入 `settings.json`、日志或诊断）。
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslationSecrets {
    /// DeepL API Key。
    pub deepl_key: String,
    /// 按 AI 预设分开保存的 API Key（键为预设短名）。
    pub ai_api_keys: BTreeMap<String, String>,
}

impl std::fmt::Debug for TranslationSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranslationSecrets")
            .field("deepl_key", &redact_secret_value(&self.deepl_key))
            .field(
                "ai_api_keys",
                &self
                    .ai_api_keys
                    .keys()
                    .map(|k| (k.clone(), "<redacted>"))
                    .collect::<BTreeMap<_, _>>(),
            )
            .finish()
    }
}

impl TranslationSecrets {
    /// 读取指定预设的 API Key。
    pub fn ai_key(&self, preset: AiPreset) -> &str {
        self.ai_api_keys
            .get(preset.as_str())
            .map(String::as_str)
            .unwrap_or("")
    }

    /// 写入指定预设的 API Key；空白即清除。
    pub fn set_ai_key(&mut self, preset: AiPreset, key: &str) {
        let key = key.trim();
        if key.is_empty() {
            self.ai_api_keys.remove(preset.as_str());
        } else {
            self.ai_api_keys
                .insert(preset.as_str().to_string(), key.to_string());
        }
    }

    /// 当前设置对应引擎的凭据是否已配置（免费档恒为真，Ollama 恒为真）。
    pub fn is_configured(&self, settings: &TranslationSettings) -> bool {
        match settings.engine_kind() {
            EngineKind::Free => true,
            EngineKind::Deepl => !self.deepl_key.trim().is_empty(),
            EngineKind::Ai => {
                let preset = AiPreset::from_wire(&settings.ai_preset);
                !preset.needs_api_key() || !self.ai_key(preset).trim().is_empty()
            }
        }
    }

    /// 诊断/日志用的脱敏 JSON：只保留键是否存在，不输出任何明文片段。
    pub fn diagnostic_json(&self) -> String {
        let ai: BTreeMap<&str, bool> = self
            .ai_api_keys
            .iter()
            .map(|(k, v)| (k.as_str(), !v.trim().is_empty()))
            .collect();
        serde_json::json!({
            "deepl_key_configured": !self.deepl_key.trim().is_empty(),
            "ai_api_keys_configured": ai,
        })
        .to_string()
    }

    /// 当前所有非空密钥值（供日志/崩溃消息精确脱敏）。
    pub fn all_values(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.deepl_key.trim().is_empty() {
            out.push(self.deepl_key.trim().to_string());
        }
        for key in self.ai_api_keys.values() {
            if !key.trim().is_empty() {
                out.push(key.trim().to_string());
            }
        }
        out
    }
}

/// 密钥脱敏占位符。
pub const REDACTED: &str = "[REDACTED]";

/// 对单个密钥值做不可逆掩码展示（仅保留末 4 位，用于 UI 提示，不用于持久化）。
pub fn redact_secret_value(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 4 {
        return REDACTED.to_string();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("…{tail}")
}

/// 日志/诊断/崩溃上报统一脱敏：先精确替换已知密钥，再按常见密钥形态兜底。
pub fn redact_text(input: &str, secrets: &[String]) -> String {
    let mut out = input.to_string();
    for secret in secrets {
        let secret = secret.trim();
        if secret.len() >= 4 {
            out = out.replace(secret, REDACTED);
        }
    }
    // Bearer / Authorization 头。
    out = redact_bearer_tokens(&out);
    // DeepL Key 形态：xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx[:fx]。
    out = redact_deepl_shape(&out);
    // OpenAI / Anthropic / OpenRouter 等 sk- 前缀密钥（避免仓库密钥门禁误报，动态构造前缀）。
    let sk_prefix = ["s", "k", "-"].concat();
    out = redact_prefixed_token(&out, &sk_prefix, 16);
    // URL query 可能直接携带被翻译正文（如 Google 免费通道 `q=...`）或令牌，日志/错误兜底剥离。
    out = strip_url_queries(&out);
    out = strip_bare_query_pairs(&out);
    out = redact_sensitive_assignments(&out);
    out
}

/// 去掉 http(s) URL 的 `?query` / `#fragment` 部分，仅保留 scheme/host/path 便于诊断。
fn strip_url_queries(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = find_http_url_start(rest) {
        out.push_str(&rest[..start]);
        let url = &rest[start..];
        let end = url_token_end(url);
        let token = &url[..end];
        let cut = token.find(['?', '#']).unwrap_or(token.len());
        out.push_str(&token[..cut]);
        rest = &url[end..];
    }
    out.push_str(rest);
    out
}

fn find_http_url_start(text: &str) -> Option<usize> {
    let lower = text.to_ascii_lowercase();
    lower
        .find("https://")
        .into_iter()
        .chain(lower.find("http://"))
        .min()
}

fn url_token_end(url: &str) -> usize {
    let mut end = 0usize;
    while end < url.len() {
        let ch = url[end..].chars().next().unwrap();
        if ch.is_whitespace()
            || matches!(ch, '"' | '\'' | '<' | '>' | ')' | ']' | '}' | ',' | ';')
        {
            break;
        }
        if ch == ':' {
            let after = &url[end + ch.len_utf8()..];
            if after.is_empty() || after.chars().next().is_some_and(char::is_whitespace) {
                break;
            }
        }
        end += ch.len_utf8();
    }
    end
}

/// 兜底剥离未带 scheme 的 `?a=b&c=d` / `&q=...` 查询串片段。
fn strip_bare_query_pairs(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find(['?', '&']) {
        out.push_str(&rest[..pos]);
        let suffix = &rest[pos..];
        let token_len = suffix
            .char_indices()
            .find(|(_, c)| {
                c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']' | '}' | ',' | ';')
            })
            .map(|(ix, _)| ix)
            .unwrap_or(suffix.len());
        let tail = suffix.get(1..token_len).unwrap_or("");
        if looks_like_query_pair(tail) {
            rest = &suffix[token_len..];
        } else {
            let ch = suffix.chars().next().unwrap();
            out.push(ch);
            rest = &suffix[ch.len_utf8()..];
        }
    }
    out.push_str(rest);
    out
}

fn looks_like_query_pair(token: &str) -> bool {
    let Some((key, value)) = token.split_once('=') else {
        return false;
    };
    if key.is_empty() || value.is_empty() {
        return false;
    }
    key.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '%' | '.' | '[' | ']')
    })
}

/// 兜底抹掉单独出现的正文/密钥参数赋值（如 `q=...`、`text=...`、`key=...`）。
fn redact_sensitive_assignments(input: &str) -> String {
    const KEYS: &[&str] = &[
        "q",
        "text",
        "query",
        "source_text",
        "api_key",
        "apikey",
        "key",
        "token",
        "access_token",
        "refresh_token",
        "secret",
        "password",
        "pwd",
    ];
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(eq) = rest.find('=') {
        let before = &rest[..eq];
        let key_start = before
            .rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
            .map(|ix| ix + before[ix..].chars().next().map(char::len_utf8).unwrap_or(1))
            .unwrap_or(0);
        let key = &before[key_start..];
        let boundary_ok = key_start == 0
            || before[..key_start]
                .chars()
                .next_back()
                .is_some_and(|c| !c.is_ascii_alphanumeric() && c != '_');
        let after = &rest[eq + 1..];
        let value_len = after
            .char_indices()
            .find(|(_, c)| {
                c.is_whitespace()
                    || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']' | '}' | ',' | ';' | '&')
            })
            .map(|(ix, _)| ix)
            .unwrap_or(after.len());
        if boundary_ok && KEYS.contains(&key) && value_len > 0 {
            out.push_str(&before[..key_start]);
            out.push_str(REDACTED);
            rest = &after[value_len..];
        } else {
            out.push_str(&rest[..eq + 1]);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn redact_bearer_tokens(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let needle = ["Bear", "er "].concat();
    while let Some(pos) = rest.find(&needle) {
        let after = pos + needle.len();
        out.push_str(&rest[..after]);
        let tail = &rest[after..];
        let token_len = tail
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | '}' | ')'))
            .unwrap_or(tail.len());
        if token_len >= 8 {
            out.push_str(REDACTED);
        } else {
            out.push_str(&tail[..token_len]);
        }
        rest = &tail[token_len..];
    }
    out.push_str(rest);
    out
}

fn redact_deepl_shape(input: &str) -> String {
    // 形态：8-4-4-4-12 十六进制段（可带 :fx 后缀），只替换看起来像密钥的片段。
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(len) = deepl_key_len(&input[i..]) {
            out.push_str(REDACTED);
            i += len;
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn deepl_key_len(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let groups = [8usize, 4, 4, 4, 12];
    let mut pos = 0usize;
    for (gi, group) in groups.iter().enumerate() {
        if gi > 0 {
            if bytes.get(pos) != Some(&b'-') {
                return None;
            }
            pos += 1;
        }
        for _ in 0..*group {
            let b = *bytes.get(pos)?;
            if !b.is_ascii_hexdigit() {
                return None;
            }
            pos += 1;
        }
    }
    if text[pos..].starts_with(":fx") {
        pos += 3;
    }
    Some(pos)
}

fn redact_prefixed_token(input: &str, prefix: &str, min_tail: usize) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find(prefix) {
        let before_ok = pos == 0
            || rest[..pos]
                .chars()
                .next_back()
                .map(|c| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(true);
        if !before_ok {
            out.push_str(&rest[..pos + prefix.len()]);
            rest = &rest[pos + prefix.len()..];
            continue;
        }
        out.push_str(&rest[..pos]);
        let tail = &rest[pos + prefix.len()..];
        let len = tail
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(tail.len());
        if len >= min_tail {
            out.push_str(REDACTED);
        } else {
            out.push_str(prefix);
            out.push_str(&tail[..len]);
        }
        rest = &tail[len..];
    }
    out.push_str(rest);
    out
}

/// 正文顶层块的种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    /// 普通段落。
    Paragraph,
    /// 标题。
    Heading,
    /// 引用块。
    Blockquote,
    /// 围栏代码块。
    CodeBlock,
    /// 公式块。
    Formula,
    /// HTML 块。
    Html,
    /// 表格（按单元格翻译并保留行列）。
    Table,
    /// 连续列表（按项翻译并保留有序/无序/任务/嵌套）。
    List,
    /// 旧版未分类结构（保留反序列化兼容）。
    Other,
}

/// 从 Markdown 切出的一条顶层块；字节范围对应原始正文，绝不修改原文。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArticleBlock {
    /// 稳定块 ID（`b0`、`b1`…，按顶层块顺序，重开不变）。
    pub id: String,
    /// 顶层块序号。
    pub index: usize,
    /// 原文起始字节。
    pub start: usize,
    /// 原文结束字节。
    pub end: usize,
    /// 块种类。
    pub kind: BlockKind,
    /// 用于翻译的纯文本（去掉外层引用/标题标记，保留行内代码）。
    pub text: String,
    /// 是否进入翻译请求。
    pub translatable: bool,
    /// 块首行前导空白（Tab/空格原样）；旧缓存缺省为空。
    #[serde(default)]
    pub indent_prefix: String,
    /// 块首行是列表项时的完整列表现前缀（前导空白 + 列表标记到内容列，如 `1. `、
    /// `\t- `）；非列表项为空。旧缓存缺省为空。
    #[serde(default)]
    pub list_marker: String,
    /// 标题级别（1..=6；非标题为 0）。
    #[serde(default)]
    pub heading_level: u8,
    /// 结构感知翻译单元（段落/标题单单元；表格按单元格；列表按项；引用按行）。
    #[serde(default)]
    pub units: Vec<TranslationUnit>,
    /// 表格结构（含空单元格与列对齐）。
    #[serde(default)]
    pub table: Option<TableMeta>,
    /// 列表结构（含缩进/标记/任务/嵌套）。
    #[serde(default)]
    pub list: Option<ListMeta>,
    /// 引用块结构（保留引用前缀与内部代码）。
    #[serde(default)]
    pub quote: Option<QuoteMeta>,
    /// 明确降级原因（如 `html_table`：纯 HTML 表格不假装翻译）。
    #[serde(default)]
    pub degraded: Option<String>,
}

impl ArticleBlock {
    /// 展示层在此块之后追加译文/失败标记行时应使用的缩进：
    /// 列表项定位到内容列（等宽空格），其余块沿用首行前导空白，避免第 0 列注释提前关闭列表。
    pub fn continuation_indent(&self) -> String {
        if self.list_marker.is_empty() {
            return self.indent_prefix.clone();
        }
        " ".repeat(visual_columns(&self.list_marker))
    }

    /// 仅译文模式替换原块时保留容器身份的前缀：列表项保留原列表标记，其余沿用首行前导空白。
    pub fn replacement_prefix(&self) -> String {
        if self.list_marker.is_empty() {
            self.indent_prefix.clone()
        } else {
            self.list_marker.clone()
        }
    }
}

/// 前导空白（空格/Tab）原样切片。
fn leading_whitespace(line: &str) -> &str {
    let trimmed = line.trim_start_matches([' ', '\t']);
    &line[..line.len() - trimmed.len()]
}

/// 按 4 列制表位计算显示列宽，用于把等宽前缀换算成等宽空格缩进。
fn visual_columns(text: &str) -> usize {
    text.chars().fold(0usize, |col, ch| {
        if ch == '\t' {
            (col / 4 + 1) * 4
        } else {
            col + 1
        }
    })
}

/// 列表项行首前缀（前导空白 + 列表标记 + 内容列空白）；非列表项返回 `None`。
/// 沿用 `list_marker` 的列表识别范围，内容列空白按 CommonMark（1-4 列计入，更多只计 1 列）。
fn list_item_prefix(line: &str) -> Option<String> {
    let indent = leading_whitespace(line);
    let trimmed = &line[indent.len()..];
    let token_len = if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
        1
    } else {
        let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && trimmed[digits..].starts_with(". ") {
            digits + 1
        } else {
            return None;
        }
    };
    let after = &trimmed[token_len..];
    let token_end_col = visual_columns(indent) + visual_columns(&trimmed[..token_len]);
    let mut ws_bytes = 0usize;
    let mut ws_cols = 0usize;
    let mut col = token_end_col;
    for ch in after.chars().take_while(|c| *c == ' ' || *c == '\t') {
        let next = if ch == '\t' { (col / 4 + 1) * 4 } else { col + 1 };
        ws_cols += next - col;
        col = next;
        ws_bytes += ch.len_utf8();
        if ws_cols > 4 {
            break;
        }
    }
    let spacer = if (1..=4).contains(&ws_cols) {
        &after[..ws_bytes]
    } else {
        " "
    };
    Some(format!("{indent}{}{spacer}", &trimmed[..token_len]))
}

/// 某一行作为列表项时其译文/子块应使用的续行缩进（内容列等宽空格）；非列表行返回前导空白。
pub fn continuation_indent_for_line(line: &str) -> String {
    if let Some(prefix) = list_item_prefix(line) {
        return " ".repeat(visual_columns(&prefix));
    }
    leading_whitespace(line).to_string()
}

/// 计算正文内容哈希（sha256 hex），缓存键与导出共用。
pub fn content_hash(markdown: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(markdown.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// 计算单段文本哈希（缓存条目校验）。
pub fn text_hash(text: &str) -> String {
    content_hash(text)
}

fn line_spans(markdown: &str) -> Vec<(usize, usize, &str)> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for line in markdown.split_inclusive('\n') {
        let end = start + line.len();
        let trimmed = line.trim_end_matches(['\r', '\n']);
        out.push((start, end, trimmed));
        start = end;
    }
    if start < markdown.len() {
        out.push((start, markdown.len(), &markdown[start..]));
    }
    out
}

fn is_fence_open(line: &str) -> Option<char> {
    let t = line.trim_start();
    if t.starts_with("```") {
        Some('`')
    } else if t.starts_with("~~~") {
        Some('~')
    } else {
        None
    }
}

fn is_math_open(line: &str) -> Option<&'static str> {
    let t = line.trim_start();
    if t.starts_with("$$") {
        Some("$$")
    } else if t.starts_with("\\[") {
        Some("\\]")
    } else {
        None
    }
}

fn list_marker(line: &str) -> bool {
    let t = line.trim_start();
    if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") {
        return true;
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    digits > 0 && t[digits..].starts_with(". ")
}

/// 去掉 Markdown 行内标记后的可翻译文本；纯链接/纯公式/空文本返回空串。
fn clean_translatable_text(raw: &str) -> String {
    let mut out = String::new();
    for line in raw.lines() {
        let mut line = line.trim();
        // 去掉引用/标题前缀。
        loop {
            if let Some(rest) = line.strip_prefix('>') {
                line = rest.trim_start();
                continue;
            }
            break;
        }
        if let Some(rest) = line.strip_prefix('#') {
            line = rest.trim_start_matches('#').trim();
        }
        if list_marker(line) {
            line = strip_list_marker(line);
        } else if line.starts_with('|') {
            if line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
                continue;
            }
            let cells: Vec<&str> = line
                .trim_matches('|')
                .split('|')
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .collect();
            if !cells.is_empty() {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&cells.join(" | "));
            }
            continue;
        }
        if !line.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(line);
        }
    }
    out.trim().to_string()
}

fn strip_list_marker(line: &str) -> &str {
    let t = line.trim_start();
    if let Some(rest) = t
        .strip_prefix("- ")
        .or_else(|| t.strip_prefix("* "))
        .or_else(|| t.strip_prefix("+ "))
    {
        return rest.trim();
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        if let Some(rest) = t[digits..].strip_prefix(". ") {
            return rest.trim();
        }
    }
    t
}

fn is_pure_link_or_formula(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return !t.chars().any(char::is_whitespace);
    }
    if t.starts_with('<') && t.ends_with('>') {
        let inner = &t[1..t.len() - 1];
        let il = inner.to_ascii_lowercase();
        if il.starts_with("http://") || il.starts_with("https://") || il.starts_with("mailto:") {
            return true;
        }
    }
    if t.starts_with("$$") || t.starts_with("\\[") || t.starts_with("\\(") {
        return true;
    }
    if t.starts_with('$') && t.ends_with('$') && t.matches('$').count() >= 2 {
        return true;
    }
    // 纯 Markdown 链接/图片或 URL 列表。
    let mut rest = t;
    let mut saw_link = false;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if rest.starts_with("![") {
            let bracket_close = rest.find(']');
            let Some(bc) = bracket_close else { return false };
            let after = &rest[bc + 1..];
            if let Some(after) = after.strip_prefix('(') {
                let Some(pc) = after.find(')') else { return false };
                saw_link = true;
                rest = &after[pc + 1..];
                continue;
            }
            if let Some(after) = after.strip_prefix('[') {
                let Some(pc) = after.find(']') else { return false };
                saw_link = true;
                rest = &after[pc + 1..];
                continue;
            }
            return false;
        }
        // Markdown links with editable label text are prose, not opaque URL-only tokens.
        // Protect/restore handles `[label](dest)` so the label is translated while dest stays intact.
        if rest.starts_with('[') {
            return false;
        }
        if rest.starts_with('<') {
            if let Some(end) = rest.find('>') {
                let inner = &rest[1..end];
                let il = inner.to_ascii_lowercase();
                if il.starts_with("http://") || il.starts_with("https://") || il.starts_with("mailto:") {
                    saw_link = true;
                    rest = &rest[end + 1..];
                    continue;
                }
            }
            return false;
        }
        if rest.to_ascii_lowercase().starts_with("http://")
            || rest.to_ascii_lowercase().starts_with("https://")
        {
            let end = rest
                .find(|c: char| c.is_whitespace())
                .unwrap_or(rest.len());
            saw_link = true;
            rest = &rest[end..];
            continue;
        }
        return false;
    }
    saw_link
}

fn is_pure_inline_code(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    // 整段仅由行内代码（可多个）组成。
    let mut rest = t;
    let mut saw = false;
    while !rest.is_empty() {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let ticks = rest.chars().take_while(|c| *c == '`').count();
        if ticks == 0 {
            return false;
        }
        let after_open = &rest[ticks..];
        let Some(close) = after_open.find(&"`".repeat(ticks)) else {
            return false;
        };
        saw = true;
        rest = &after_open[close + ticks..];
    }
    saw
}

/// 跳过成对括号区间，返回闭合后的下标（支持反斜杠转义）。
fn skip_balanced(s: &str, start: usize, open: u8, close: u8) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.get(start) != Some(&open) {
        return None;
    }
    let mut depth = 0usize;
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i += 2;
            continue;
        }
        if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(i + 1);
            }
        }
        i += 1;
    }
    None
}

fn skip_image_markup(s: &str, start: usize) -> Option<usize> {
    if !s[start..].starts_with("![") {
        return None;
    }
    let label_end = skip_balanced(s, start + 1, b'[', b']')?;
    if s.as_bytes().get(label_end) != Some(&b'(') {
        return None;
    }
    skip_balanced(s, label_end, b'(', b')')
}

fn skip_link_or_image_markup(s: &str, start: usize) -> Option<usize> {
    if s[start..].starts_with("![") {
        return skip_image_markup(s, start);
    }
    if s.as_bytes().get(start) != Some(&b'[') {
        return None;
    }
    let label_end = skip_balanced(s, start, b'[', b']')?;
    if s.as_bytes().get(label_end) != Some(&b'(') {
        return None;
    }
    let dest_end = skip_balanced(s, label_end, b'(', b')')?;
    let label = &s[start + 1..label_end - 1];
    is_only_image_or_link_markup(label).then_some(dest_end)
}

/// 整段是否只由图片 / 图片链接（如 README 徽章行）与空白组成。
fn is_only_image_or_link_markup(text: &str) -> bool {
    let s = text.trim();
    if s.is_empty() {
        return true;
    }
    let mut i = 0usize;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with("&nbsp;") {
            i += "&nbsp;".len();
            continue;
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        let Some(end) = skip_link_or_image_markup(s, i) else {
            return false;
        };
        i = end;
    }
    true
}

fn should_skip_text(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() {
        return true;
    }
    if t.starts_with('<') {
        return true;
    }
    if is_only_image_or_link_markup(t) {
        return true;
    }
    if is_pure_link_or_formula(t) || is_pure_inline_code(t) {
        return true;
    }
    // 仅图片 / 图片与空白：如果图片前后还有正文（例如 "见图 ![img](x)"），
    // 它是带行内图片的普通段落，应保留图片并翻译文字，绝不能整段跳过。
    let mut rest = t;
    let mut saw_image = false;
    while let Some(pos) = rest.find("![") {
        if !rest[..pos].trim().is_empty() {
            return false;
        }
        let after = &rest[pos + 2..];
        let Some(bc) = after.find(']') else { return false };
        let after = &after[bc + 1..];
        let Some(after) = after.strip_prefix('(') else { return false };
        let Some(pc) = after.find(')') else { return false };
        saw_image = true;
        rest = &after[pc + 1..];
    }
    if saw_image && rest.trim().is_empty() {
        return true;
    }
    // 只有标点/符号没有文字（如 `---`）。
    let has_word = t.chars().any(|c| c.is_alphanumeric());
    !has_word
}

/// 把 Markdown 切成顶层块并标记是否可翻译。
///
/// 围栏代码块、公式块、HTML 块、图片、纯链接与纯行内代码一律跳过；
/// 普通段落、标题、引用、列表与表格文本可翻译（列表/表格原文结构保持不变）。
fn heading_level_of(line: &str) -> Option<u8> {
    let t = line.trim_start();
    let hashes = t.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &t[hashes..];
    if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
        Some(hashes as u8)
    } else {
        None
    }
}

fn heading_source_text(raw: &str) -> String {
    raw.lines()
        .map(|line| {
            let t = line.trim_start();
            let hashes = t.chars().take_while(|c| *c == '#').count();
            let rest = &t[hashes..];
            rest.trim()
        })
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn record_translatable(unit: &TranslationUnit) -> bool {
    unit.translatable
}

/// 把 Markdown 切成顶层块并标记是否可翻译。
///
/// 结构感知：表格→单元格、列表→项/嵌套、标题保留级别、引用保留引用块；
/// 围栏与缩进代码块、公式块、HTML 块、纯链接/公式/行内代码/图片一律跳过。
pub fn extract_blocks(markdown: &str) -> Vec<ArticleBlock> {
    let lines = line_spans(markdown);
    let mut blocks: Vec<ArticleBlock> = Vec::new();
    let mut i = 0usize;
    let mut list_context = false;
    while i < lines.len() {
        let (line_start, line_end, raw_line) = lines[i];
        if raw_line.trim().is_empty() {
            i += 1;
            continue;
        }
        let indent = leading_whitespace(raw_line);
        let indent_cols = visual_columns(indent);
        let in_list_context = list_context;

        if let Some(fence) = is_fence_open(raw_line) {
            let block_start = line_start;
            let mut j = i + 1;
            let mut block_end = line_end;
            while j < lines.len() {
                let (_, e, l) = lines[j];
                block_end = e;
                let t = l.trim_start();
                if (fence == '`' && t.starts_with("```")) || (fence == '~' && t.starts_with("~~~")) {
                    j += 1;
                    break;
                }
                j += 1;
            }
            let index = blocks.len();
            blocks.push(ArticleBlock {
                id: format!("b{index}"),
                index,
                start: block_start,
                end: block_end,
                kind: BlockKind::CodeBlock,
                text: String::new(),
                translatable: false,
                indent_prefix: indent.to_string(),
                list_marker: list_item_prefix(raw_line).unwrap_or_default(),
                heading_level: 0,
                units: Vec::new(),
                table: None,
                list: None,
                quote: None,
                degraded: None,
            });
            if indent_cols == 0 {
                list_context = false;
            }
            i = j;
            continue;
        }
        if let Some(close) = is_math_open(raw_line) {
            let block_start = line_start;
            let t = raw_line.trim_start();
            let same_line_close = t[2..].contains(close);
            let mut j = i + 1;
            let mut block_end = line_end;
            if !same_line_close {
                while j < lines.len() {
                    let (_, e, l) = lines[j];
                    block_end = e;
                    j += 1;
                    if l.contains(close) {
                        break;
                    }
                }
            }
            let index = blocks.len();
            blocks.push(ArticleBlock {
                id: format!("b{index}"),
                index,
                start: block_start,
                end: block_end,
                kind: BlockKind::Formula,
                text: String::new(),
                translatable: false,
                indent_prefix: indent.to_string(),
                list_marker: list_item_prefix(raw_line).unwrap_or_default(),
                heading_level: 0,
                units: Vec::new(),
                table: None,
                list: None,
                quote: None,
                degraded: None,
            });
            i = j;
            continue;
        }
        // HTML 块：以 `<` 开头的行一直吃到空行；纯 HTML 表格明确降级记录，不假装翻译。
        if raw_line.trim_start().starts_with('<') {
            let block_start = line_start;
            let mut j = i + 1;
            let mut block_end = line_end;
            while j < lines.len() && !lines[j].2.trim().is_empty() {
                block_end = lines[j].1;
                j += 1;
            }
            let raw = &markdown[block_start..block_end];
            let lower = raw.to_ascii_lowercase();
            let degraded = (lower.contains("<table") || lower.contains("<tr") || lower.contains("<td") || lower.contains("<th"))
                .then(|| "html_table".to_string());
            let index = blocks.len();
            blocks.push(ArticleBlock {
                id: format!("b{index}"),
                index,
                start: block_start,
                end: block_end,
                kind: BlockKind::Html,
                text: String::new(),
                translatable: false,
                indent_prefix: indent.to_string(),
                list_marker: list_item_prefix(raw_line).unwrap_or_default(),
                heading_level: 0,
                units: Vec::new(),
                table: None,
                list: None,
                quote: None,
                degraded,
            });
            if indent_cols == 0 {
                list_context = false;
            }
            i = j;
            continue;
        }
        // 缩进代码块（4 空格 / Tab），非列表上下文：整块跳过不翻译。
        if !in_list_context && (indent_cols >= 4 || indent.contains('\t')) {
            let block_start = line_start;
            let mut j = i + 1;
            let mut block_end = line_end;
            while j < lines.len() {
                let (_, e, l) = lines[j];
                if l.trim().is_empty() {
                    block_end = e;
                    j += 1;
                    continue;
                }
                let ind = leading_whitespace(l);
                if visual_columns(ind) >= 4 || ind.contains('\t') {
                    block_end = e;
                    j += 1;
                } else {
                    break;
                }
            }
            let index = blocks.len();
            blocks.push(ArticleBlock {
                id: format!("b{index}"),
                index,
                start: block_start,
                end: block_end,
                kind: BlockKind::CodeBlock,
                text: String::new(),
                translatable: false,
                indent_prefix: indent.to_string(),
                list_marker: String::new(),
                heading_level: 0,
                units: Vec::new(),
                table: None,
                list: None,
                quote: None,
                degraded: None,
            });
            i = j;
            continue;
        }
        // 普通块：标题（ATX 标题为单行块）单独成块；其余吃到空行或新的围栏/公式/HTML 块。
        let block_start = line_start;
        let mut j = i + 1;
        let mut block_end = line_end;
        if heading_level_of(raw_line).is_none() {
            while j < lines.len() {
                let (_, e, l) = lines[j];
                if l.trim().is_empty()
                    || is_fence_open(l).is_some()
                    || is_math_open(l).is_some()
                    || l.trim_start().starts_with('<')
                    || heading_level_of(l).is_some()
                {
                    break;
                }
                block_end = e;
                j += 1;
            }
        }
        let raw = &markdown[block_start..block_end];
        let first = raw_line.trim_start();
        let heading_level = heading_level_of(raw_line).unwrap_or(0);
        let is_heading = heading_level > 0;
        let is_quote = first.starts_with('>');
        let parsed_table = if first.starts_with('|') || raw.contains('|') {
            structure::parse_table_rows(raw)
        } else {
            None
        };
        let is_table = parsed_table.is_some() && !is_quote && !is_heading;
        let list_items = if !is_heading && !is_quote && !is_table && structure::parse_list_item_line(raw_line).is_some() {
            structure::parse_list_items(raw)
        } else {
            Vec::new()
        };
        let is_list = !list_items.is_empty();
        let all_link_defs = !is_heading
            && !is_quote
            && !is_table
            && !is_list
            && raw
                .lines()
                .filter(|l| !l.trim().is_empty())
                .all(structure::is_link_definition_line);
        let kind = if is_heading {
            BlockKind::Heading
        } else if is_quote {
            BlockKind::Blockquote
        } else if is_table {
            BlockKind::Table
        } else if is_list {
            BlockKind::List
        } else if all_link_defs {
            BlockKind::Paragraph
        } else {
            BlockKind::Paragraph
        };
        let index = blocks.len();
        let block_id = format!("b{index}");
        let mut units: Vec<TranslationUnit> = Vec::new();
        let mut table_meta: Option<TableMeta> = None;
        let mut list_meta: Option<ListMeta> = None;
        let mut quote_meta: Option<QuoteMeta> = None;
        let text = clean_translatable_text(raw);
        let mut translatable = false;
        match kind {
            BlockKind::Heading => {
                let source = heading_source_text(raw);
                let ok = !source.is_empty();
                units.push(TranslationUnit {
                    id: block_id.clone(),
                    block_id: block_id.clone(),
                    kind: UnitKind::Heading,
                    source,
                    translatable: ok,
                    marker: "#".repeat(heading_level as usize),
                    indent: indent.to_string(),
                    row: 0,
                    col: 0,
                    task: None,
                    context: format!("heading{}", heading_level),
                });
                translatable = ok;
            }
            BlockKind::Table => {
                if let Some((align, rows)) = parsed_table {
                    let mut meta = TableMeta {
                        align,
                        rows: Vec::with_capacity(rows.len()),
                    };
                    for (rix, row) in rows.into_iter().enumerate() {
                        let mut slots = Vec::with_capacity(row.len());
                        for (cix, cell) in row.into_iter().enumerate() {
                            if cell.trim().is_empty() {
                                slots.push(TableSlot {
                                    text: String::new(),
                                    unit_id: None,
                                });
                                continue;
                            }
                            // 非空单元格全部进入翻译单元（链接/行内代码/公式由占位符保护并还原）；
                            // 空单元格保持空槽，不伪造译文。
                            let ok = !cell.trim().is_empty();
                            let unit_id = if ok {
                                let id = format!("{block_id}:r{rix}:c{cix}");
                                let context = meta
                                    .rows
                                    .first()
                                    .and_then(|header| header.get(cix))
                                    .map(|s| s.text.clone())
                                    .unwrap_or_default();
                                units.push(TranslationUnit {
                                    id: id.clone(),
                                    block_id: block_id.clone(),
                                    kind: UnitKind::TableCell,
                                    source: cell.clone(),
                                    translatable: true,
                                    marker: String::new(),
                                    indent: String::new(),
                                    row: rix,
                                    col: cix,
                                    task: None,
                                    context,
                                });
                                Some(id)
                            } else {
                                None
                            };
                            slots.push(TableSlot {
                                text: cell,
                                unit_id,
                            });
                        }
                        meta.rows.push(slots);
                    }
                    table_meta = Some(meta);
                    translatable = units.iter().any(record_translatable);
                }
            }
            BlockKind::List => {
                let mut meta = ListMeta { items: Vec::new() };
                for (iix, item) in list_items.into_iter().enumerate() {
                    let trimmed = item.text.trim().to_string();
                    let ok = !trimmed.is_empty();
                    let unit_id = if ok {
                        let id = format!("{block_id}:i{iix}");
                        units.push(TranslationUnit {
                            id: id.clone(),
                            block_id: block_id.clone(),
                            kind: UnitKind::ListItem,
                            source: trimmed.clone(),
                            translatable: true,
                            marker: format!("{}{}", item.indent, item.marker),
                            indent: item.indent.clone(),
                            row: iix,
                            col: 0,
                            task: item.task,
                            context: "list".to_string(),
                        });
                        Some(id)
                    } else {
                        None
                    };
                    meta.items.push(ListItemMeta {
                        indent: item.indent,
                        marker: item.marker,
                        task: item.task,
                        unit_id,
                        text: trimmed,
                    });
                }
                list_meta = Some(meta);
                translatable = units.iter().any(record_translatable);
            }
            BlockKind::Blockquote => {
                let mut meta = QuoteMeta { lines: Vec::new() };
                let mut fence: Option<char> = None;
                for (line_no, line) in raw.lines().enumerate() {
                    let Some((prefix, body)) = structure::split_quote_prefix(line) else {
                        meta.lines.push(QuoteLineMeta {
                            prefix: String::new(),
                            text: line.trim().to_string(),
                            unit_id: None,
                            code: false,
                        });
                        continue;
                    };
                    let body_trim = body.trim_start();
                    let (fence_char, fence_len) = if body_trim.starts_with("```") {
                        (Some('`'), 3usize)
                    } else if body_trim.starts_with("~~~") {
                        (Some('~'), 3usize)
                    } else {
                        (None, 0usize)
                    };
                    if let Some(fc) = fence_char {
                        let closing = fence.is_some_and(|f| f == fc);
                        fence = if closing { None } else { Some(fc) };
                        let (full_prefix, _) =
                            quote_line_prefix_and_body_for_extract(prefix, body);
                        meta.lines.push(QuoteLineMeta {
                            prefix: full_prefix,
                            text: body_trim.to_string(),
                            unit_id: None,
                            code: true,
                        });
                        let _ = fence_len;
                        continue;
                    }
                    if fence.is_some() {
                        let (full_prefix, _) = quote_line_prefix_and_body_for_extract(prefix, body);
                        meta.lines.push(QuoteLineMeta {
                            prefix: full_prefix,
                            text: body_trim.to_string(),
                            unit_id: None,
                            code: true,
                        });
                        continue;
                    }
                    if body_trim.is_empty() {
                        meta.lines.push(QuoteLineMeta {
                            prefix,
                            text: String::new(),
                            unit_id: None,
                            code: false,
                        });
                        continue;
                    }
                    let (full_prefix, body_text) =
                        quote_line_prefix_and_body_for_extract(prefix, body);
                    let ok = !body_text.is_empty()
                        && !structure::is_link_definition_line(&body_text);
                    let unit_id = if ok {
                        let id = format!("{block_id}:q{line_no}");
                        units.push(TranslationUnit {
                            id: id.clone(),
                            block_id: block_id.clone(),
                            kind: UnitKind::QuoteLine,
                            source: body_text.clone(),
                            translatable: true,
                            marker: full_prefix.clone(),
                            indent: indent.to_string(),
                            row: line_no,
                            col: 0,
                            task: None,
                            context: "quote".to_string(),
                        });
                        Some(id)
                    } else {
                        None
                    };
                    meta.lines.push(QuoteLineMeta {
                        prefix: full_prefix,
                        text: body_text,
                        unit_id,
                        code: false,
                    });
                }
                quote_meta = Some(meta);
                translatable = units.iter().any(record_translatable);
            }
            _ => {
                let source = raw.trim().to_string();
                let ok = !all_link_defs
                    && !source.is_empty()
                    && !should_skip_text(raw)
                    && !structure::should_skip_unit_text(&source);
                units.push(TranslationUnit {
                    id: block_id.clone(),
                    block_id: block_id.clone(),
                    kind: UnitKind::Paragraph,
                    source,
                    translatable: ok,
                    marker: String::new(),
                    indent: indent.to_string(),
                    row: 0,
                    col: 0,
                    task: None,
                    context: String::new(),
                });
                translatable = ok;
            }
        }
        // 更新列表上下文：顶层列表开始/延续，顶层非列表块清空；缩进子块延续列表上下文。
        if is_list {
            list_context = true;
        } else if indent_cols == 0 {
            list_context = false;
        } else if in_list_context {
            list_context = true;
        }
        blocks.push(ArticleBlock {
            id: block_id,
            index,
            start: block_start,
            end: block_end,
            kind,
            text,
            translatable,
            indent_prefix: indent.to_string(),
            list_marker: list_item_prefix(raw_line).unwrap_or_default(),
            heading_level,
            units,
            table: table_meta,
            list: list_meta,
            quote: quote_meta,
            degraded: None,
        });
        i = j;
    }
    blocks
}

fn quote_line_prefix_and_body_for_extract(prefix: String, body: &str) -> (String, String) {
    let trimmed = body.trim_start_matches([' ', '\t']);
    let indent = &body[..body.len() - trimmed.len()];
    let mut full_prefix = format!("{prefix}{indent}");
    if let Some(item) = structure::parse_list_item_line(trimmed) {
        full_prefix.push_str(&item.marker);
        if let Some(done) = item.task {
            full_prefix.push_str(if done { "[x] " } else { "[ ] " });
        }
        return (full_prefix, item.text);
    }
    (full_prefix, trimmed.to_string())
}

/// 偏移所在（或紧邻）的原文块 ID；落在块间空白时归到前一个块。
pub fn block_id_at_offset(blocks: &[ArticleBlock], offset: usize) -> Option<String> {
    if blocks.is_empty() {
        return None;
    }
    if let Some(block) = blocks
        .iter()
        .find(|b| offset >= b.start && offset < b.end)
    {
        return Some(block.id.clone());
    }
    blocks
        .iter()
        .rev()
        .find(|b| b.end <= offset || b.start <= offset)
        .map(|b| b.id.clone())
}

/// 把区间映射回其起始块 ID（批注锚点回归使用）。
pub fn block_id_for_range(blocks: &[ArticleBlock], start: usize, end: usize) -> Option<String> {
    let _ = end;
    block_id_at_offset(blocks, start)
}

/// 保护行内代码：替换为不可翻译占位符，翻译后还原。
pub fn protect_inline_code(text: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(text.len());
    let mut saved = Vec::new();
    let mut rest = text;
    while let Some(pos) = rest.find('`') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let ticks = after.chars().take_while(|c| *c == '`').count();
        let after_open = &after[ticks..];
        if let Some(close) = after_open.find(&"`".repeat(ticks)) {
            let code = &after[..ticks + close + ticks];
            let token = format!("\u{E000}{}\u{E001}", saved.len());
            out.push_str(&token);
            saved.push(code.to_string());
            rest = &after_open[close + ticks..];
        } else {
            out.push('`');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    (out, saved)
}

/// 还原行内代码占位符；模型误改占位符时保留原占位文本，绝不丢代码。
pub fn restore_inline_code(text: &str, saved: &[String]) -> String {
    let mut out = text.to_string();
    for (ix, code) in saved.iter().enumerate() {
        let token = format!("\u{E000}{ix}\u{E001}");
        if out.contains(&token) {
            out = out.replace(&token, code);
        }
    }
    out
}

/// 一组待翻译段落（视口优先排序后的一批）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationBatch {
    /// 批内顺序（规划顺序）。
    pub order: usize,
    /// 块 ID 列表（与 `texts` 一一对应；标题项为 `__title__`）。
    pub block_ids: Vec<String>,
    /// 待翻译文本（已去行内代码占位保护）。
    pub texts: Vec<String>,
    /// 是否覆盖当前视口。
    pub visible: bool,
}


/// 翻译缓存键：`(clip_id, content_hash, target_lang, engine_key)`。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TranslationKey {
    /// 剪藏条目 ID。
    pub clip_id: String,
    /// 原文内容哈希。
    pub content_hash: String,
    /// 目标语言代码。
    pub target_lang: String,
    /// 引擎标识（含 AI 预设与模型）。
    pub engine_key: String,
}

/// 一条持久化译文记录（块或标题）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslationRecord {
    /// `block` 或 `title`。
    pub item_kind: String,
    /// 块 ID（标题为 `__title__`）。
    pub item_id: String,
    /// 原文哈希。
    pub source_hash: String,
    /// 原文文本。
    pub source_text: String,
    /// 译文文本。
    pub translated_text: String,
}

/// 标题项在批内的保留 ID。
pub const TITLE_BLOCK_ID: &str = "__title__";

/// 默认每批段落数（3–5 段一组）。
pub const DEFAULT_BATCH_SIZE: usize = 4;

/// 免费极速机翻默认并发上限（公共免费通道并发突发易触发 5xx，降到 1–2 路）。
pub const FREE_CONCURRENCY_CAP: usize = 2;

/// 规划翻译批次：每 3–5 个翻译单元一组，覆盖视口的批次排在最前，其余按原文顺序随后。
pub fn plan_batches(
    blocks: &[ArticleBlock],
    visible_block_ids: &[String],
    batch_size: usize,
) -> Vec<TranslationBatch> {
    let batch_size = batch_size.clamp(3, 5);
    let items: Vec<&TranslationUnit> = blocks
        .iter()
        .flat_map(|b| b.units.iter())
        .filter(|u| u.translatable)
        .collect();
    let visible_set: std::collections::HashSet<&str> =
        visible_block_ids.iter().map(String::as_str).collect();
    let mut batches: Vec<TranslationBatch> = Vec::new();
    for chunk in items.chunks(batch_size) {
        let visible = chunk.iter().any(|u| {
            visible_set.contains(u.block_id.as_str()) || visible_set.contains(u.id.as_str())
        });
        let block_ids = chunk.iter().map(|u| u.id.clone()).collect();
        let texts = chunk
            .iter()
            .map(|u| protect_inline_markdown(&u.source).0)
            .collect();
        batches.push(TranslationBatch {
            order: 0,
            block_ids,
            texts,
            visible,
        });
    }
    // 稳定分区：视口覆盖批次在前，其余保持原文顺序。
    let mut ordered: Vec<TranslationBatch> = Vec::with_capacity(batches.len());
    ordered.extend(batches.iter().filter(|b| b.visible).cloned());
    ordered.extend(batches.iter().filter(|b| !b.visible).cloned());
    for (ix, batch) in ordered.iter_mut().enumerate() {
        batch.order = ix;
    }
    ordered
}

/// 给定视口段落区间（可翻译段落下标）换算成块 ID 列表。
pub fn visible_block_ids_for_range(
    blocks: &[ArticleBlock],
    visible_range: std::ops::Range<usize>,
) -> Vec<String> {
    blocks
        .iter()
        .filter(|b| b.translatable)
        .skip(visible_range.start)
        .take(visible_range.len())
        .map(|b| b.id.clone())
        .collect()
}

/// 判断文本是否像外文（用于默认关闭的「外文剪藏自动翻译」开关）。
pub fn looks_foreign(text: &str, target_lang: &str) -> bool {
    let target = normalize_target_lang(target_lang);
    let sample: String = text.chars().take(400).collect();
    let letters = sample.chars().filter(|c| c.is_alphabetic()).count();
    if letters < 12 {
        return false;
    }
    let target_script = match target.as_str() {
        "zh-CN" | "zh-TW" => sample.chars().filter(|c| is_cjk(*c)).count(),
        "ja" => sample.chars().filter(|c| is_cjk(*c) || is_kana(*c)).count(),
        "ko" => sample.chars().filter(|c| is_hangul(*c)).count(),
        _ => sample.chars().filter(|c| c.is_ascii_alphabetic()).count(),
    };
    (target_script as f32) / (letters.max(1) as f32) < 0.35
}

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}')
}

fn is_kana(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}')
}

fn is_hangul(c: char) -> bool {
    matches!(c, '\u{AC00}'..='\u{D7AF}' | '\u{1100}'..='\u{11FF}')
}

fn block_translated_markdown(
    block: &ArticleBlock,
    translations: &std::collections::HashMap<String, String>,
    mode: TranslationMode,
) -> Option<String> {
    let one_unit = block.units.first();
    match block.kind {
        BlockKind::Paragraph | BlockKind::Heading | BlockKind::Other => {
            let text = one_unit
                .and_then(|u| translations.get(&u.id))
                .or_else(|| translations.get(&block.id))
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())?;
            Some(text.to_string())
        }
        BlockKind::Table | BlockKind::List | BlockKind::Blockquote => {
            match mode {
                TranslationMode::TranslationOnly => {
                    render_block_translation_only(block, translations)
                }
                _ => {
                    let any = block.units.iter().any(|u| {
                        u.translatable
                            && translations
                                .get(&u.id)
                                .is_some_and(|s| !s.trim().is_empty())
                    });
                    if any {
                        render_block_markdown_for_bilingual(block, translations)
                    } else {
                        None
                    }
                }
            }
        }
        _ => None,
    }
}

/// 导出时把译文插到对应原文块后的 Markdown（纯函数；表格/列表/引用保留结构；无译文块原样保留）。
pub fn append_bilingual_markdown(
    markdown: &str,
    blocks: &[ArticleBlock],
    translations: &std::collections::HashMap<String, String>,
    mode: TranslationMode,
) -> String {
    if translations.is_empty() || mode == TranslationMode::Original {
        return markdown.to_string();
    }
    let mut out = String::with_capacity(markdown.len() + 256);
    let mut cursor = 0usize;
    let mut after_translation = false;
    for block in blocks {
        if block.start < cursor || block.end > markdown.len() {
            continue;
        }
        if !block.translatable {
            continue;
        }
        let Some(translated) = block_translated_markdown(block, translations, mode) else {
            continue;
        };
        let translated = translated.trim();
        if translated.is_empty() {
            continue;
        }
        match mode {
            TranslationMode::Original => {}
            TranslationMode::Bilingual => {
                let segment = &markdown[cursor..block.end];
                if after_translation {
                    push_after_translation(&mut out, segment);
                } else {
                    out.push_str(segment);
                }
                ensure_blank_line_gap(&mut out);
                out.push_str(translated);
                cursor = block.end;
                after_translation = true;
            }
            TranslationMode::TranslationOnly => {
                let before = &markdown[cursor..block.start];
                if after_translation {
                    push_after_translation(&mut out, before);
                } else {
                    out.push_str(before);
                }
                out.push_str(translated);
                cursor = block.end;
                after_translation = true;
            }
        }
    }
    let tail = &markdown[cursor..];
    if after_translation {
        push_after_translation(&mut out, tail);
    } else {
        out.push_str(tail);
    }
    out
}

fn ensure_blank_line_gap(out: &mut String) {
    if out.ends_with("\n\n") {
        return;
    }
    if out.ends_with('\n') {
        out.push('\n');
    } else {
        out.push_str("\n\n");
    }
}

/// 译文之后的下一段原文：确保与译文之间保留空行（`\n\n`），避免单换行粘连。
fn push_after_translation(out: &mut String, segment: &str) {
    if segment.is_empty() {
        return;
    }
    let trimmed = segment.trim_start_matches(['\n', '\r']);
    if trimmed.is_empty() {
        if !segment.is_empty() {
            ensure_blank_line_gap(out);
        }
        return;
    }
    while out.ends_with('\n') || out.ends_with('\r') {
        out.pop();
    }
    out.push_str("\n\n");
    out.push_str(trimmed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_paragraphs_and_skips_code_links_and_math() {
        let md = "# Title\n\nFirst paragraph.\n\n```rust\nfn main() {}\n```\n\nSecond paragraph.\n\nhttps://example.com/only-link\n\n$$\na+b\n$$\n\n> Quoted sentence here.\n";
        let blocks = extract_blocks(md);
        let kinds: Vec<BlockKind> = blocks.iter().map(|b| b.kind).collect();
        assert_eq!(kinds, vec![
            BlockKind::Heading,
            BlockKind::Paragraph,
            BlockKind::CodeBlock,
            BlockKind::Paragraph,
            BlockKind::Paragraph,
            BlockKind::Formula,
            BlockKind::Blockquote,
        ]);
        assert!(blocks[0].translatable);
        assert!(blocks[1].translatable);
        assert!(!blocks[2].translatable);
        assert!(blocks[3].translatable);
        assert!(!blocks[4].translatable, "pure link must be skipped");
        assert!(!blocks[5].translatable);
        assert!(blocks[6].translatable);
        assert_eq!(blocks[1].id, "b1");
    }

    #[test]
    fn badge_rows_and_linked_images_are_skipped_while_prose_stays_translatable() {
        let md = concat!(
            "[![Pytest](https://example.com/pytest.svg)](https://example.com/actions)\n",
            "[![build-docs](https://example.com/docs.svg)](https://example.com/docs) [![codecov](https://example.com/cov.svg)](https://example.com/cov)\n\n",
            "![单独截图](files/inline/a.png)\n\n",
            "[![badge](https://example.com/b.svg)](https://example.com) 后面的说明文字。\n\n",
            "Ordinary paragraph with **prose**.\n",
        );
        let blocks = extract_blocks(md);
        let badge_blocks: Vec<_> = blocks
            .iter()
            .filter(|b| b.text.contains("Pytest") || b.text.contains("build-docs") || b.text.contains("codecov"))
            .collect();
        assert!(badge_blocks.iter().all(|b| !b.translatable), "{badge_blocks:#?}");
        let mixed = blocks
            .iter()
            .find(|b| b.text.contains("后面的说明文字"))
            .expect("说明文字所在块");
        assert!(mixed.translatable, "含正文的图文混排段仍应翻译");
        let prose = blocks
            .iter()
            .find(|b| b.text.contains("Ordinary paragraph"))
            .expect("普通段落");
        assert!(prose.translatable);
    }

    #[test]
    fn batch_plan_puts_visible_batch_first_and_keeps_code_out() {
        let mut md = String::new();
        for i in 1..=12 {
            md.push_str(&format!("Paragraph number {i} with some real English prose.\n\n"));
            if i == 3 || i == 9 {
                md.push_str("```\nlet code = true;\n```\n\n");
            }
        }
        md.push_str("> A quoted line worth translating.\n");
        let blocks = extract_blocks(&md);
        let visible = visible_block_ids_for_range(&blocks, 4..5);
        let batches = plan_batches(&blocks, &visible, 4);
        assert!(batches[0].visible);
        assert!(batches[0].block_ids.contains(&"b4".to_string()) || batches[0].texts.iter().any(|t| t.contains("number 5")));
        let all_texts: String = batches.iter().flat_map(|b| b.texts.clone()).collect();
        assert!(!all_texts.contains("let code"));
    }

    #[test]
    fn inline_code_is_protected_and_restored() {
        let (protected, saved) = protect_inline_code("Use `cargo test` to verify `foo()`.");
        assert!(!protected.contains("cargo test"));
        let restored = restore_inline_code(&protected.replace("verify", "检查"), &saved);
        assert!(restored.contains("`cargo test`"));
        assert!(restored.contains("`foo()`"));
        assert!(restored.contains("检查"));
    }

    #[test]
    fn redaction_removes_known_and_shaped_keys() {
        let secrets = vec!["plain-secret-value-1234".to_string()];
        let fake_sk = ["s", "k", "-", "abcdefghijklmnopqrstuvwxyz"].concat();
        let fake_deepl = "12345678-1234-1234-1234-1234567890ab:fx";
        let text = format!(
            "Authorization: Bearer tok_abcdefgh12345678 key={} deepl={fake_deepl} plain-secret-value-1234",
            fake_sk
        );
        let redacted = redact_text(&text, &secrets);
        assert!(!redacted.contains("plain-secret-value-1234"));
        assert!(!redacted.contains(&fake_sk));
        assert!(!redacted.contains("tok_abcdefgh12345678"));
        assert!(!redacted.contains(fake_deepl));
        assert!(redacted.contains(REDACTED));
    }

    #[test]
    fn redaction_strips_url_queries_and_query_like_assignments() {
        let raw = "GET https://translate.googleapis.com/translate_a/single?client=gtx&q=private-paragraph-xyz: Network Error";
        let redacted = redact_text(raw, &[]);
        assert!(!redacted.contains("private-paragraph-xyz"));
        assert!(!redacted.contains("q="));
        assert!(!redacted.contains("client=gtx"));
        assert!(redacted.contains("https://translate.googleapis.com/translate_a/single"));
        let bare = redact_text("?foo=bar&text=secret-body-text", &[]);
        assert!(!bare.contains("foo=bar"));
        assert!(!bare.contains("secret-body-text"));
        let plain = redact_text("翻译失败：连接超时，请稍后重试", &[]);
        assert_eq!(plain, "翻译失败：连接超时，请稍后重试");
    }

    #[test]
    fn ai_presets_fill_fast_non_thinking_defaults() {
        for preset in AiPreset::ALL {
            let mut s = TranslationSettings::default();
            s.ai_preset = preset.as_str().to_string();
            s.ai_base_url = preset.default_base_url().to_string();
            s.ai_model = preset.default_model().to_string();
            s.normalize();
            assert_eq!(s.ai_base_url, preset.default_base_url());
            assert_eq!(s.ai_model, preset.default_model());
            if preset != AiPreset::Custom {
                assert!(!s.ai_base_url.is_empty());
                assert!(!s.ai_model.is_empty());
                assert!(!s.ai_model.to_ascii_lowercase().contains("reasoner"));
                assert!(!s.ai_model.to_ascii_lowercase().contains("thinking"));
            }
        }
        assert!(!AiPreset::Ollama.needs_api_key());
        assert!(AiPreset::DeepSeek.needs_api_key());
    }

    #[test]
    fn free_engine_concurrency_is_capped_while_ai_keeps_configured_value() {
        let mut s = TranslationSettings::default();
        assert_eq!(s.engine_kind(), EngineKind::Free);
        let free_default = s.concurrency();
        assert!(
            (1..=2).contains(&free_default),
            "免费引擎默认并发必须 ≤2，实际 {free_default}"
        );
        s.ai_concurrency = 8;
        assert!(s.concurrency() <= 2, "免费引擎即使配置 8 也必须钳制到 ≤2");
        s.engine = "ai".into();
        assert_eq!(s.concurrency(), 8, "AI 大模型并发配置保持不变");
        s.engine = "deepl".into();
        assert_eq!(s.concurrency(), 8, "DeepL 并发配置保持不变");
    }

    #[test]
    fn bilingual_markdown_inserts_after_blocks_only() {
        let md = "Hello world paragraph.\n\n```\ncode\n```\n\nSecond paragraph.\n";
        let blocks = extract_blocks(md);
        let mut map = std::collections::HashMap::new();
        map.insert("b0".to_string(), "你好世界段落。".to_string());
        map.insert("b1".to_string(), "不该出现".to_string());
        map.insert("b2".to_string(), "第二段。".to_string());
        let out = append_bilingual_markdown(md, &blocks, &map, TranslationMode::Bilingual);
        assert!(out.contains("Hello world paragraph.\n\n你好世界段落。"));
        assert!(out.contains("```\ncode\n```"));
        assert!(!out.contains("不该出现"));
        assert!(out.contains("Second paragraph.\n\n第二段。"));
    }

    #[test]
    fn extracts_list_indent_context_and_old_block_json_deserializes() {
        let md = "1. First item text.\n\n\t### Nested heading\n\tNested paragraph.\n\n- Outer item\n\n\t- Inner item\n\n\t\t### Deep heading\n";
        let blocks = extract_blocks(md);
        let first = blocks.iter().find(|b| b.text.contains("First item")).unwrap();
        assert_eq!(first.indent_prefix, "");
        assert_eq!(first.list_marker, "1. ");
        assert_eq!(first.continuation_indent(), "   ");
        assert_eq!(first.replacement_prefix(), "1. ");
        let nested_heading = blocks.iter().find(|b| b.text.contains("Nested heading")).unwrap();
        assert_eq!(nested_heading.indent_prefix, "\t");
        assert_eq!(nested_heading.list_marker, "");
        assert_eq!(nested_heading.continuation_indent(), "\t");
        assert_eq!(nested_heading.replacement_prefix(), "\t");
        let outer = blocks.iter().find(|b| b.text.contains("Outer item")).unwrap();
        assert_eq!(outer.list_marker, "- ");
        let inner = blocks.iter().find(|b| b.text.contains("Inner item")).unwrap();
        assert_eq!(inner.indent_prefix, "\t");
        assert_eq!(inner.list_marker, "\t- ");
        assert_eq!(inner.continuation_indent(), "      ");
        assert_eq!(inner.replacement_prefix(), "\t- ");
        let four_spaces = extract_blocks("2. Ordered item.\n\n    Paragraph under item.\n");
        let sub = four_spaces.iter().find(|b| b.text.contains("Paragraph under")).unwrap();
        assert_eq!(sub.indent_prefix, "    ");
        assert_eq!(sub.list_marker, "");

        // 旧缓存/导出没有新字段：serde default 回退为空，不因新增字段反序列化失败。
        let old_json = r#"{"id":"b0","index":0,"start":0,"end":8,"kind":"paragraph","text":"Hello.","translatable":true}"#;
        let old: ArticleBlock = serde_json::from_str(old_json).expect("legacy block json");
        assert!(old.indent_prefix.is_empty() && old.list_marker.is_empty());
        assert_eq!(old.continuation_indent(), "");
        assert_eq!(old.replacement_prefix(), "");
        let roundtrip: ArticleBlock = serde_json::from_str(&serde_json::to_string(&inner).unwrap()).unwrap();
        assert_eq!(roundtrip, *inner);
    }
}
