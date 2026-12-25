//! 自部署云同步服务端（Cloudflare Worker）客户端适配。
//!
//! 服务端契约见 `services/cloud-sync-worker/shared/protocol.json` 与 `README.md`：
//! 所有受保护端点使用 `Authorization: Bearer <connection_key>`，对象写入
//! `PUT /v1/objects/{kind}/{sha}` 原始字节，头部通过 `PUT /v1/head` 的
//! `expected_etag` 做原子 CAS，成功/失败响应为紧凑 JSON。
//!
//! 回环地址（`127.0.0.1` / `::1` / `localhost`）默认构造强制直连，避免系统代理
//! 劫持本地服务与测试 stub；非回环地址禁用自动重定向（防止 `Authorization`
//! 泄露到跨源主机）。连接密钥、配对码与部署令牌只存在于内存与请求头中，绝不
//! 进入 `Debug`、错误文案或日志。

use std::fmt;
use std::io::Read;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use url::{Host, Url};

use crate::sync::catalog::{
    canonical_manifest_json, is_valid_catalog_id, parse_catalog_manifest,
    validate_catalog_manifest, CatalogManifest,
};
use crate::sync::protocol::{
    ensure_protocol, sha256_hex, verify_object_for_key, Head, ObjectKey, CHUNK_SIZE_BYTES,
    CHUNK_THRESHOLD_BYTES,
};
use crate::sync::remote::{
    CatalogManifestRemote, CatalogPutOutcome, HeadRef, RemoteError, RemoteErrorKind, SyncRemote,
};

/// 自部署同步服务端协议标识（与 `shared/protocol.json` 对齐）。
pub const SELFHOST_PROTOCOL: &str = "fullfold-sync/1";
/// 健康检查期望的服务标识。
const SELFHOST_SERVICE: &str = "fullfold-cloud-sync";
/// 响应体读取上限（64 MiB），同时作为 JSON 对象的协议大小上限。
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;

/// 自部署同步配置；`Debug` 输出对连接密钥脱敏。
#[derive(Clone, PartialEq, Eq)]
pub struct SelfHostConfig {
    /// 服务根地址（`http://` 或 `https://`，不含用户名/密码、查询参数与锚点；
    /// 构造后端时去掉首尾空白与末尾 `/`）。
    pub url: String,
    /// 连接密钥（`qk_` 开头；`Debug` 始终脱敏，绝不进入错误消息）。
    pub connection_key: String,
}

impl fmt::Debug for SelfHostConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SelfHostConfig")
            .field("url", &redact_url_userinfo(&self.url))
            .field("connection_key", &"<redacted>")
            .finish()
    }
}

/// 一次性配对码（`qp_` 开头）；`Debug` 输出对码值脱敏。
#[derive(Clone, PartialEq, Eq)]
pub struct PairingCode {
    /// 配对码（`Debug` 始终脱敏）。
    pub code: String,
    /// 服务端给出的过期时间（Unix 毫秒）。
    pub expires_at_ms: i64,
    /// 本机生成时刻（Unix 毫秒）。
    pub created_ms: i64,
}

impl fmt::Debug for PairingCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingCode")
            .field("code", &"<redacted>")
            .field("expires_at_ms", &self.expires_at_ms)
            .field("created_ms", &self.created_ms)
            .finish()
    }
}

/// `GET /v1/health` 的结构化结果。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HealthInfo {
    /// 服务端整体是否健康。
    pub ok: bool,
    /// 服务标识（期望 `fullfold-cloud-sync`）。
    pub service: String,
    /// 协议标识（期望 `fullfold-sync/1`）。
    pub protocol: String,
    /// 对象存储模式（`r2` 或 `do`）。
    pub storage: String,
}

struct RawResponse {
    status: u16,
    retry_after: Option<Duration>,
    body: Vec<u8>,
}

#[derive(Default)]
struct ParsedError {
    code: String,
    retry_after_ms: Option<u64>,
    current: Option<Head>,
}

#[derive(Deserialize)]
struct HeadEnvelope {
    head: Head,
    etag: String,
}

#[derive(Deserialize)]
struct EtagPayload {
    etag: String,
}

#[derive(Deserialize)]
struct ConnectionKeyPayload {
    connection_key: String,
}

#[derive(Deserialize)]
struct PairingCodePayload {
    code: String,
    expires_at_ms: i64,
}

#[derive(Serialize)]
struct PairBody<'a> {
    code: &'a str,
}

#[derive(Serialize)]
struct PutHeadBody<'a> {
    head: &'a Head,
    expected_etag: Option<&'a str>,
}

#[derive(Serialize)]
struct PutCatalogBody<'a> {
    manifest: &'a CatalogManifest,
    expected_etag: Option<&'a str>,
}

#[derive(Deserialize)]
struct CatalogEnvelope {
    manifest: serde_json::Value,
    #[serde(default)]
    etag: String,
}

#[derive(Deserialize)]
struct LibraryPayload {
    library_id: String,
}

/// 自部署同步远端；`Debug` 输出脱敏，不含连接密钥或认证头。
pub struct SelfHostedRemote {
    config: SelfHostConfig,
    agent: ureq::Agent,
}

impl fmt::Debug for SelfHostedRemote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SelfHostedRemote")
            .field("config", &self.config)
            .finish()
    }
}

/// 即使配置尚未通过校验，`Debug` 也不泄露 URL 内嵌的 userinfo。
fn redact_url_userinfo(raw: &str) -> String {
    if let Some(scheme_end) = raw.find("://") {
        let rest = &raw[scheme_end + 3..];
        if let Some(at) = rest.find('@') {
            return format!("{}://<redacted>@{}", &raw[..scheme_end], &rest[at + 1..]);
        }
    }
    raw.to_string()
}

fn config_error(message: impl Into<String>) -> RemoteError {
    RemoteError::new(RemoteErrorKind::Config(message.into()))
}

fn is_success(status: u16) -> bool {
    (200..300).contains(&status)
}

/// 判定 URL 主机是否为回环（`127.0.0.1` / `::1` / `localhost`，忽略大小写）。
fn is_loopback_url(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw.trim()) else {
        return false;
    };
    match url.host() {
        Some(Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// 生成配对码专用短超时 Agent：界面要求 10 秒内给出结果，不能用长同步的 30 秒读超时。
fn pairing_code_agent_for(base_url: &str) -> ureq::Agent {
    let connect = Duration::from_secs(4);
    let read = Duration::from_secs(6);
    if is_loopback_url(base_url) {
        crate::net::direct_agent_with_timeouts(connect, read, 0)
    } else {
        crate::net::agent_with_timeouts(connect, read, 0)
    }
}

/// 默认 Agent：回环地址强制直连（绕过系统/手动代理），非回环禁用自动重定向。
fn default_agent_for(base_url: &str) -> ureq::Agent {
    if is_loopback_url(base_url) {
        crate::net::direct_agent_with_timeouts(
            crate::net::CONNECT_TIMEOUT,
            crate::net::READ_TIMEOUT,
            0,
        )
    } else {
        crate::net::agent_with_redirects(0)
    }
}

/// 校验并归一化服务根地址：去首尾空白与末尾 `/`，拒绝非 http(s)、userinfo、
/// 查询参数、锚点与空主机。
fn normalize_base_url(raw: &str) -> Result<String, RemoteError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(config_error("同步服务地址不能为空。"));
    }
    let url = Url::parse(trimmed)
        .map_err(|_| config_error("同步服务地址不是合法 URL，请填写 http(s):// 地址。"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(config_error("同步服务地址必须以 http:// 或 https:// 开头。"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(config_error("同步服务地址不能包含用户名或密码。"));
    }
    if url.host_str().map(str::is_empty).unwrap_or(true) {
        return Err(config_error("同步服务地址缺少主机名。"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(config_error("同步服务地址不能带查询参数或锚点。"));
    }
    Ok(trimmed.trim_end_matches('/').to_string())
}

fn validate_header_secret(
    label: &str,
    raw: &str,
    empty_message: &str,
) -> Result<String, RemoteError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(config_error(empty_message));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(config_error(format!("{label}包含非法字符。")));
    }
    Ok(trimmed.to_string())
}

fn normalize_connection_key(raw: &str) -> Result<String, RemoteError> {
    validate_header_secret("连接密钥", raw, "连接密钥不能为空。")
}

fn normalize_setup_token(raw: &str) -> Result<String, RemoteError> {
    validate_header_secret("部署令牌", raw, "部署令牌不能为空。")
}

fn normalize_pairing_code(raw: &str) -> Result<String, RemoteError> {
    validate_header_secret("配对码", raw, "配对码不能为空。")
}

/// 单次 HTTP 请求；不跟随重定向（Agent 已禁用），状态码无论 2xx/4xx/5xx 都
/// 作为 [`RawResponse`] 返回，只有传输/读取失败映射为 `Network`。
fn send_request(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    auth: Option<&str>,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<RawResponse, RemoteError> {
    let mut request = agent.request(method, url);
    for (name, value) in headers {
        request = request.set(name, value);
    }
    if let Some(auth) = auth {
        request = request.set("Authorization", auth);
    }
    let result = match body {
        Some(bytes) => request.send_bytes(bytes),
        None => request.call(),
    };
    let response = match result {
        Ok(response) => response,
        Err(ureq::Error::Status(_, response)) => response,
        Err(ureq::Error::Transport(_)) => {
            return Err(RemoteError::new(RemoteErrorKind::Network));
        }
    };
    let status = response.status();
    let retry_after = response.header("retry-after").and_then(parse_retry_after);
    let mut response_body = Vec::new();
    if method != "HEAD" {
        let mut reader = response.into_reader().take(MAX_RESPONSE_BYTES + 1);
        reader
            .read_to_end(&mut response_body)
            .map_err(|_| RemoteError::new(RemoteErrorKind::Network))?;
        if response_body.len() as u64 > MAX_RESPONSE_BYTES {
            return Err(RemoteError::protocol(format!(
                "响应体超过 {MAX_RESPONSE_BYTES} 字节上限"
            )));
        }
    }
    Ok(RawResponse {
        status,
        retry_after,
        body: response_body,
    })
}

fn parse_retry_after(value: &str) -> Option<Duration> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(seconds) = trimmed.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc2822(trimmed) {
        let millis = (parsed.with_timezone(&chrono::Utc) - chrono::Utc::now())
            .num_milliseconds()
            .max(0);
        return Some(Duration::from_millis(millis as u64));
    }
    for format in ["%a, %d %b %Y %H:%M:%S GMT", "%A, %d-%b-%y %H:%M:%S GMT"] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, format) {
            let target = chrono::DateTime::from_naive_utc_and_offset(naive, chrono::Utc);
            let millis = (target - chrono::Utc::now()).num_milliseconds().max(0);
            return Some(Duration::from_millis(millis as u64));
        }
    }
    None
}

fn parse_error_envelope(body: &[u8]) -> ParsedError {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) else {
        return ParsedError::default();
    };
    let error = value.get("error");
    let code = error
        .and_then(|item| item.get("code"))
        .and_then(|item| item.as_str())
        .unwrap_or("")
        .to_string();
    let retry_after_ms = error
        .and_then(|item| item.get("retry_after_ms"))
        .and_then(|item| item.as_u64());
    let current = value
        .get("current")
        .filter(|item| !item.is_null())
        .and_then(|item| serde_json::from_value::<Head>(item.clone()).ok())
        .filter(|head| head.validate().is_ok());
    ParsedError {
        code,
        retry_after_ms,
        current,
    }
}

/// 服务端错误码是否属于可安全回显的受限字符集。
fn is_safe_error_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 64
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// 从错误响应体提取受限字符集错误码；绝不回显任意响应体文本。
fn safe_error_code(body: &[u8]) -> Option<String> {
    let code = parse_error_envelope(body).code;
    is_safe_error_code(&code).then_some(code)
}

/// 状态码 + 服务端错误码的描述片段；只回显受限字符集的短错误码，绝不回显响应体。
fn status_code_suffix(status: u16, code: &str) -> String {
    if is_safe_error_code(code) {
        format!("HTTP {status}（{code}）")
    } else {
        format!("HTTP {status}")
    }
}

fn classify_error_kind(
    status: u16,
    code: &str,
    retry_after: Option<Duration>,
) -> RemoteErrorKind {
    match code {
        // 配对码过期映射为 Permission（SelfHosted 人话为「配对码已过期…」）。
        "pair_expired" => return RemoteErrorKind::Permission,
        // 部署已完成属于不可重试的状态拒绝（而非网络/协议异常）。
        "already_initialized" => return RemoteErrorKind::Permission,
        "quota_exceeded" => return RemoteErrorKind::QuotaExceeded,
        "invalid_head" | "invalid_parent" | "invalid_object" | "invalid_object_key"
        | "too_large" | "invalid_request" => {
            return RemoteErrorKind::Protocol(status_code_suffix(status, code));
        }
        _ => {}
    }
    match status {
        401 => RemoteErrorKind::Auth,
        403 => RemoteErrorKind::Permission,
        409 if code == "conflict" => RemoteErrorKind::Conflict { current: None },
        409 => RemoteErrorKind::Protocol(status_code_suffix(status, code)),
        400 | 413 | 422 => RemoteErrorKind::Protocol(status_code_suffix(status, code)),
        429 => RemoteErrorKind::RateLimited { retry_after },
        503 if retry_after.is_some() => RemoteErrorKind::RateLimited { retry_after },
        507 => RemoteErrorKind::QuotaExceeded,
        500..=599 => RemoteErrorKind::Server { status },
        _ => RemoteErrorKind::Protocol(status_code_suffix(status, code)),
    }
}

fn classify_response(response: &RawResponse) -> RemoteError {
    let parsed = parse_error_envelope(&response.body);
    let retry_after = parsed
        .retry_after_ms
        .map(Duration::from_millis)
        .or(response.retry_after);
    let mut kind = classify_error_kind(response.status, &parsed.code, retry_after);
    if let RemoteErrorKind::Conflict { current } = &mut kind
        && current.is_none()
        && parsed.code == "conflict"
        && let Some(head) = parsed.current
    {
        let head_id = head.head_id.clone();
        *current = Some(HeadRef {
            head,
            token: Some(head_id),
        });
    }
    RemoteError::new(kind)
}

/// 按 HTTP 状态码与服务端错误码映射为 [`RemoteError`]（不含 `retry_after` 与
/// `current` 细节，供 UI 分支与跨语言向量测试使用）。
///
/// 映射规则与 `services/cloud-sync-worker/shared/vectors.json` 的
/// `error_classification` 完全一致：`401 unauthorized` → `Auth`；
/// `401 pair_expired` → `Permission`；`409 conflict` → `Conflict`；
/// `409 already_initialized` → `Permission`；`429` → `RateLimited`；
/// `507`/`quota_exceeded` → `QuotaExceeded`；`503`（无 `Retry-After`）→
/// `Server { 503 }`；`400`/`413`/`422` 与 `invalid_*` 错误码 → `Protocol`。
pub fn classify_selfhost_error(status: u16, code: &str) -> RemoteError {
    RemoteError::new(classify_error_kind(status, code, None))
}

fn parse_connection_key_response(body: &[u8]) -> Result<String, RemoteError> {
    let payload: ConnectionKeyPayload = serde_json::from_slice(body)
        .map_err(|_| RemoteError::protocol("连接密钥响应格式非法"))?;
    normalize_connection_key(&payload.connection_key)
        .map_err(|_| RemoteError::protocol("连接密钥响应字段非法"))
}

fn parse_head_envelope(body: &[u8]) -> Result<HeadRef, RemoteError> {
    let envelope: HeadEnvelope =
        serde_json::from_slice(body).map_err(|_| RemoteError::protocol("头部响应格式非法"))?;
    envelope
        .head
        .validate()
        .map_err(|error| RemoteError::protocol(error.to_string()))?;
    if envelope.etag.trim().is_empty() {
        return Err(RemoteError::protocol("头部响应缺少 etag"));
    }
    Ok(HeadRef {
        head: envelope.head,
        token: Some(envelope.etag),
    })
}

fn validate_health(health: &HealthInfo) -> Result<(), RemoteError> {
    if !health.ok {
        return Err(RemoteError::protocol("服务器健康检查未通过"));
    }
    if health.service != SELFHOST_SERVICE {
        return Err(RemoteError::protocol("服务器服务标识不匹配"));
    }
    ensure_protocol(&health.protocol)
        .map_err(|error| RemoteError::protocol(error.to_string()))
}

fn fetch_health(agent: &ureq::Agent, base_url: &str) -> Result<HealthInfo, RemoteError> {
    let url = format!("{base_url}/v1/health");
    let response = send_request(agent, "GET", &url, None, &[], None)?;
    if response.status != 200 {
        return Err(classify_response(&response));
    }
    let health: HealthInfo = serde_json::from_slice(&response.body)
        .map_err(|_| RemoteError::protocol("健康检查响应格式非法"))?;
    validate_health(&health)?;
    Ok(health)
}

impl SelfHostedRemote {
    /// 按配置构造后端：回环地址（`127.0.0.1`、`::1`、`localhost`）强制直连，
    /// 非回环地址走进程代理但禁用自动重定向。
    pub fn new(config: SelfHostConfig) -> Result<Self, RemoteError> {
        let agent = default_agent_for(&config.url);
        Self::with_agent(config, agent)
    }

    /// 使用调用方提供的 `ureq::Agent` 构造（测试回环直连或自定义超时用；调用方
    /// 应传入 `redirects = 0` 的 Agent，跨源跳转仍不会携带 Bearer）。
    pub fn with_agent(config: SelfHostConfig, agent: ureq::Agent) -> Result<Self, RemoteError> {
        let url = normalize_base_url(&config.url)?;
        let connection_key = normalize_connection_key(&config.connection_key)?;
        Ok(Self {
            config: SelfHostConfig {
                url,
                connection_key,
            },
            agent,
        })
    }

    /// 归一化后的当前配置（只读）。
    pub fn config(&self) -> &SelfHostConfig {
        &self.config
    }

    /// 对象的完整远端 URL：`{url}/v1/objects/{kind}/{sha}`。
    pub fn object_url(&self, key: &ObjectKey) -> Result<String, RemoteError> {
        key.validate()
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        Ok(format!(
            "{}/v1/objects/{}",
            self.config.url,
            key.relative_path()
        ))
    }

    /// 生成一次性配对码（`POST /v1/pairing-codes`，Bearer 鉴权）。
    pub fn create_pairing_code(&self) -> Result<PairingCode, RemoteError> {
        let url = format!("{}/v1/pairing-codes", self.config.url);
        let agent = pairing_code_agent_for(&self.config.url);
        let auth = format!("Bearer {}", self.config.connection_key);
        let response = send_request(
            &agent,
            "POST",
            &url,
            Some(&auth),
            &[("Content-Type", "application/json")],
            Some(b""),
        )?;
        if response.status != 200 && response.status != 201 {
            return Err(classify_response(&response));
        }
        let payload: PairingCodePayload = serde_json::from_slice(&response.body)
            .map_err(|_| RemoteError::protocol("配对码响应格式非法"))?;
        if payload.code.trim().is_empty() {
            return Err(RemoteError::protocol("配对码响应缺少 code"));
        }
        Ok(PairingCode {
            code: payload.code,
            expires_at_ms: payload.expires_at_ms,
            created_ms: crate::util::now_ms(),
        })
    }

    fn send_authed(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
    ) -> Result<RawResponse, RemoteError> {
        let auth = format!("Bearer {}", self.config.connection_key);
        send_request(
            &self.agent,
            method,
            url,
            Some(&auth),
            headers,
            body,
        )
    }
}

impl SyncRemote for SelfHostedRemote {
    fn test_connection(&self) -> Result<(), RemoteError> {
        fetch_health(&self.agent, &self.config.url)?;
        let url = format!("{}/v1/head", self.config.url);
        let response = self.send_authed("GET", &url, &[], None)?;
        if response.status == 200 {
            parse_head_envelope(&response.body)?;
            return Ok(());
        }
        if response.status == 404 && parse_error_envelope(&response.body).code == "no_head" {
            return Ok(());
        }
        Err(classify_response(&response))
    }

    fn test_connection_readonly(&self) -> Result<(), RemoteError> {
        // GET /v1/health + GET /v1/head 本身即只读，不含任何写请求。
        self.test_connection()
    }

    fn get_head(&self) -> Result<Option<HeadRef>, RemoteError> {
        let url = format!("{}/v1/head", self.config.url);
        let response = self.send_authed("GET", &url, &[], None)?;
        if response.status == 200 {
            return parse_head_envelope(&response.body).map(Some);
        }
        if response.status == 404 && parse_error_envelope(&response.body).code == "no_head" {
            return Ok(None);
        }
        Err(classify_response(&response))
    }

    fn put_head(&self, expected: Option<&HeadRef>, new: &Head) -> Result<HeadRef, RemoteError> {
        new.validate()
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let expected_etag: Option<&str> = match expected {
            None => None,
            Some(reference) => Some(
                reference
                    .token
                    .as_deref()
                    .filter(|token| !token.trim().is_empty())
                    .unwrap_or(reference.head.head_id.as_str()),
            ),
        };
        let body = serde_json::to_vec(&PutHeadBody {
            head: new,
            expected_etag,
        })
        .map_err(|_| RemoteError::protocol("头部请求序列化失败"))?;
        let url = format!("{}/v1/head", self.config.url);
        let response = self.send_authed(
            "PUT",
            &url,
            &[("Content-Type", "application/json")],
            Some(&body),
        )?;
        if is_success(response.status) {
            let payload: EtagPayload = serde_json::from_slice(&response.body)
                .map_err(|_| RemoteError::protocol("头部写入响应格式非法"))?;
            if payload.etag.trim().is_empty() {
                return Err(RemoteError::protocol("头部写入响应缺少 etag"));
            }
            return Ok(HeadRef {
                head: new.clone(),
                token: Some(payload.etag),
            });
        }
        Err(classify_response(&response))
    }

    fn object_exists(&self, key: &ObjectKey) -> Result<bool, RemoteError> {
        let url = self.object_url(key)?;
        let response = self.send_authed("HEAD", &url, &[], None)?;
        match response.status {
            200 | 204 => Ok(true),
            404 => Ok(false),
            _ => Err(classify_response(&response)),
        }
    }

    fn get_object(&self, key: &ObjectKey) -> Result<Option<Vec<u8>>, RemoteError> {
        let url = self.object_url(key)?;
        let response = self.send_authed("GET", &url, &[], None)?;
        if response.status == 404 && parse_error_envelope(&response.body).code == "not_found" {
            return Ok(None);
        }
        if !is_success(response.status) {
            return Err(classify_response(&response));
        }
        verify_object_for_key(key, &response.body)
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        Ok(Some(response.body))
    }

    fn put_object(&self, key: &ObjectKey, bytes: &[u8]) -> Result<(), RemoteError> {
        key.validate()
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let size = bytes.len() as u64;
        let limit_error = match key {
            ObjectKey::Blob(_) if size > CHUNK_THRESHOLD_BYTES => Some(format!(
                "Blob 超过 {CHUNK_THRESHOLD_BYTES} 字节上限，应改用分块"
            )),
            ObjectKey::Chunk(_) if size == 0 || size > CHUNK_SIZE_BYTES => {
                Some(format!("Chunk 大小非法：{size} 字节"))
            }
            ObjectKey::FileIndex(_) | ObjectKey::Tree(_) | ObjectKey::Commit(_)
                if size > MAX_RESPONSE_BYTES =>
            {
                Some(format!("JSON 对象超过 {MAX_RESPONSE_BYTES} 字节上限"))
            }
            _ => None,
        };
        if let Some(message) = limit_error {
            return Err(RemoteError::protocol(message));
        }
        verify_object_for_key(key, bytes)
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let url = self.object_url(key)?;
        let response = self.send_authed(
            "PUT",
            &url,
            &[("Content-Type", "application/octet-stream")],
            Some(bytes),
        )?;
        if is_success(response.status) {
            Ok(())
        } else {
            Err(classify_response(&response))
        }
    }

    fn delete_object(&self, key: &ObjectKey) -> Result<(), RemoteError> {
        let url = self.object_url(key)?;
        let response = self.send_authed("DELETE", &url, &[], None)?;
        if is_success(response.status) || response.status == 404 {
            Ok(())
        } else {
            Err(classify_response(&response))
        }
    }

    fn get_catalog_manifest(&self) -> Result<Option<CatalogManifestRemote>, RemoteError> {        let url = format!("{}/v1/catalog", self.config.url);
        let response = self.send_authed("GET", &url, &[], None)?;
        if response.status == 200 {
            let envelope: CatalogEnvelope = serde_json::from_slice(&response.body)
                .map_err(|_| RemoteError::protocol("catalog 清单响应格式非法"))?;
            let manifest: CatalogManifest = serde_json::from_value(envelope.manifest)
                .map_err(|_| RemoteError::protocol("catalog 清单字段非法"))?;
            validate_catalog_manifest(&manifest, None)
                .map_err(|error| RemoteError::protocol(error.to_string()))?;
            let bytes = canonical_manifest_json(&manifest).into_bytes();
            let computed = sha256_hex(&bytes);
            let etag = if envelope.etag.trim().is_empty() {
                computed
            } else {
                envelope.etag
            };
            return Ok(Some(CatalogManifestRemote {
                manifest_bytes: bytes,
                etag,
            }));
        }
        if response.status == 404 {
            let code = parse_error_envelope(&response.body).code;
            if code == "no_catalog" {
                return Ok(None);
            }
            // 旧 Worker 无 /v1/catalog（404 not_found）或未知路由：按不支持处理。
            return Err(RemoteError::new(RemoteErrorKind::Unsupported));
        }
        if response.status == 405 || response.status == 501 {
            return Err(RemoteError::new(RemoteErrorKind::Unsupported));
        }
        Err(classify_response(&response))
    }

    fn catalog_library_id(&self, _local_library_id: &str) -> Result<String, RemoteError> {
        let url = format!("{}/v1/library", self.config.url);
        let response = self.send_authed("GET", &url, &[], None)?;
        if response.status == 200 {
            let payload: LibraryPayload = serde_json::from_slice(&response.body)
                .map_err(|_| RemoteError::protocol("库身份响应格式非法"))?;
            if !is_valid_catalog_id(&payload.library_id) {
                return Err(RemoteError::protocol("库身份响应字段非法"));
            }
            return Ok(payload.library_id);
        }
        if response.status == 404 || response.status == 405 || response.status == 501 {
            // 旧 Worker 无 /v1/library 路由：按不支持处理，桌面跳过 catalog 发布。
            return Err(RemoteError::new(RemoteErrorKind::Unsupported));
        }
        Err(classify_response(&response))
    }

    fn catalog_remote_fingerprint(&self) -> String {
        format!("selfhost|{}", self.config.url)
    }

    fn put_catalog_manifest(
        &self,
        manifest_bytes: &[u8],
        expected_etag: Option<&str>,
    ) -> Result<CatalogPutOutcome, RemoteError> {
        let manifest = parse_catalog_manifest(manifest_bytes, None)
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let body = serde_json::to_vec(&PutCatalogBody {
            manifest: &manifest,
            expected_etag,
        })
        .map_err(|_| RemoteError::protocol("catalog 请求序列化失败"))?;
        let url = format!("{}/v1/catalog", self.config.url);
        let response = self.send_authed(
            "PUT",
            &url,
            &[("Content-Type", "application/json")],
            Some(&body),
        )?;
        if is_success(response.status) {
            let payload: EtagPayload = serde_json::from_slice(&response.body)
                .map_err(|_| RemoteError::protocol("catalog 写入响应格式非法"))?;
            if payload.etag.trim().is_empty() {
                return Err(RemoteError::protocol("catalog 写入响应缺少 etag"));
            }
            return Ok(CatalogPutOutcome::Stored {
                etag: payload.etag,
            });
        }
        if response.status == 404 || response.status == 405 || response.status == 501 {
            // 旧 Worker 无 /v1/catalog 路由：静默降级为不支持。
            return Err(RemoteError::new(RemoteErrorKind::Unsupported));
        }
        if response.status == 409 {
            let envelope: serde_json::Value =
                serde_json::from_slice(&response.body).unwrap_or(serde_json::Value::Null);
            let etag = envelope
                .get("etag")
                .and_then(|value| value.as_str())
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            let current = envelope
                .get("current")
                .filter(|value| !value.is_null())
                .and_then(|value| serde_json::from_value::<CatalogManifest>(value.clone()).ok())
                .and_then(|manifest| {
                    validate_catalog_manifest(&manifest, None).ok().map(|_| {
                        let bytes = canonical_manifest_json(&manifest).into_bytes();
                        let current_etag = etag
                            .clone()
                            .unwrap_or_else(|| sha256_hex(&bytes));
                        CatalogManifestRemote {
                            manifest_bytes: bytes,
                            etag: current_etag,
                        }
                    })
                });
            return Ok(CatalogPutOutcome::Conflict { current, etag });
        }
        Err(classify_response(&response))
    }
}

/// 查询自部署服务健康状态（`GET /v1/health`，无需鉴权）。
///
/// 非 200、响应 JSON 非法、服务标识或协议版本不匹配均返回对应错误。
pub fn selfhost_health(base_url: &str) -> Result<HealthInfo, RemoteError> {
    let base = normalize_base_url(base_url)?;
    let agent = default_agent_for(&base);
    fetch_health(&agent, &base)
}

/// 初始化失败详情：保留原有 [`RemoteError`] 分类，并附带服务端受限字符集错误码
///（`forbidden` / `already_initialized` / `setup_disabled` 等），供上层给出精准人话。
/// 错误码已过滤，绝不包含部署令牌、连接密钥或响应体原文。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfHostSetupFailure {
    /// 通用远端错误分类（重试决策与兜底文案）。
    pub error: RemoteError,
    /// 服务端错误码（仅安全短码；传输/本地校验失败时为 `None`）。
    pub code: Option<String>,
}

/// 首次初始化自部署服务的细分结果：行为与 [`selfhost_setup`] 一致，额外返回安全
/// 错误码供调用方区分 `forbidden` / `already_initialized` / `setup_disabled`。
pub fn selfhost_setup_with_code(
    base_url: &str,
    setup_token: &str,
) -> Result<String, SelfHostSetupFailure> {
    let failure = |error: RemoteError| SelfHostSetupFailure { error, code: None };
    let base = normalize_base_url(base_url).map_err(failure)?;
    let token = normalize_setup_token(setup_token).map_err(failure)?;
    let agent = default_agent_for(&base);
    let url = format!("{base}/v1/setup");
    let response = send_request(
        &agent,
        "POST",
        &url,
        None,
        &[("X-Setup-Token", token.as_str())],
        Some(b""),
    )
    .map_err(failure)?;
    if response.status != 200 {
        return Err(SelfHostSetupFailure {
            error: classify_response(&response),
            code: safe_error_code(&response.body),
        });
    }
    parse_connection_key_response(&response.body).map_err(failure)
}

/// 首次初始化自部署服务（`POST /v1/setup`，`X-Setup-Token` 鉴权），返回仅此时
/// 可见的 `qk_` 连接密钥。
///
/// `403 forbidden` 与 `409 already_initialized` 均映射为 `Permission`（不可重试，
/// 调用方据此提示服务已完成初始化或令牌错误）；`503 setup_disabled`（无
/// `Retry-After`）映射为 `Server { 503 }`。部署令牌绝不进入错误文案。
pub fn selfhost_setup(base_url: &str, setup_token: &str) -> Result<String, RemoteError> {
    selfhost_setup_with_code(base_url, setup_token).map_err(|failure| failure.error)
}

/// 用一次性配对码换取当前连接密钥（`POST /v1/pair`，无需鉴权）。
///
/// `401 pair_expired` → `Permission`（人话「配对码已过期，请在已连接的电脑上重新
/// 生成。」）；`401 pair_invalid`/`unauthorized` → `Auth`；`503 pair_unavailable`
/// → `Server { 503 }`。配对码绝不进入错误文案。
pub fn selfhost_pair(base_url: &str, pairing_code: &str) -> Result<String, RemoteError> {
    let base = normalize_base_url(base_url)?;
    let code = normalize_pairing_code(pairing_code)?;
    let agent = default_agent_for(&base);
    let url = format!("{base}/v1/pair");
    let body = serde_json::to_vec(&PairBody { code: &code })
        .map_err(|_| RemoteError::protocol("配对请求序列化失败"))?;
    let response = send_request(
        &agent,
        "POST",
        &url,
        None,
        &[("Content-Type", "application/json")],
        Some(&body),
    )?;
    if response.status != 200 {
        return Err(classify_response(&response));
    }
    parse_connection_key_response(&response.body)
}
