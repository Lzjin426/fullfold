//! Cloudflare API 与 Worker 就绪探测的 HTTP 小工具：地址校验、Agent 选择、
//! 响应读取上限、Cloudflare 信封解析与 multipart 组装。
//!
//! 所有请求不跟随自动重定向（回环强制直连），错误响应体绝不进入错误文案：
//! 只保留固定状态码与受限数字错误码，避免把令牌或被回显的输入带进日志。

use std::io::Read;
use std::time::Duration;

use serde_json::Value;
use url::{Host, Url};

use super::{DeployError, DeployErrorKind};

/// 单次 API 响应读取上限（8 MiB）：健康检查与 Cloudflare 控制面响应都很小。
pub(crate) const MAX_API_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;

/// 原始 HTTP 响应。
pub(crate) struct HttpResponse {
    /// HTTP 状态码。
    pub status: u16,
    /// 响应体字节（HEAD 为空）。
    pub body: Vec<u8>,
}

/// 解析后的 Cloudflare API 信封；`parsed` 为 `false` 表示响应体不是合法 JSON。
pub(crate) struct CfEnvelope {
    /// HTTP 状态码。
    pub status: u16,
    /// 是否为 2xx。
    pub ok_status: bool,
    /// 响应体是否成功解析为 JSON 对象。
    pub parsed: bool,
    /// 信封 `success` 字段。
    pub success: bool,
    /// 信封 `result` 字段。
    pub result: Value,
    /// 信封顶层 `result_info`（分页信息，可选）。
    pub result_info: Option<Value>,
    /// 信封 `errors[].code` 数字码列表。
    pub error_codes: Vec<u32>,
    /// 信封 `errors[].message` 文本（只用于内部幂等判定，绝不回显）。
    pub error_texts: Vec<String>,
}

/// 判定 URL 主机是否为回环（`127.0.0.1` / `::1` / `localhost`，忽略大小写）。
pub(crate) fn is_loopback_url(raw: &str) -> bool {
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

fn validate_http_url(raw: &str, label: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("{label}不能为空。"));
    }
    let url = Url::parse(trimmed).map_err(|_| format!("{label}不是合法 URL。"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!("{label}必须以 http:// 或 https:// 开头。"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(format!("{label}不能包含用户名或密码。"));
    }
    if url.host_str().map(str::is_empty).unwrap_or(true) {
        return Err(format!("{label}缺少主机名。"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(format!("{label}不能带查询参数或锚点。"));
    }
    if url.scheme() == "http" && !is_loopback_url(trimmed) {
        return Err(format!("{label}必须使用 HTTPS（仅本机回环允许 HTTP）。"));
    }
    Ok(trimmed.trim_end_matches('/').to_string())
}

/// 校验并归一化 Cloudflare API 基址（去末尾 `/`；非回环强制 HTTPS）。
pub(crate) fn normalize_api_base(raw: &str) -> Result<String, String> {
    validate_http_url(raw, "Cloudflare API 地址")
}

/// 校验并归一化 Worker 基址：非回环强制 HTTPS、拒绝路径/查询/锚点/userinfo
/// （测试用回环覆盖地址允许 `http://127.0.0.1:port`，但同样不得带路径或查询）。
pub(crate) fn normalize_worker_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let url = Url::parse(trimmed).map_err(|_| "Worker 地址不是合法 URL。".to_string())?;
    let path = url.path();
    if !path.is_empty() && path != "/" {
        return Err("Worker 地址不能带路径。".to_string());
    }
    validate_http_url(raw, "Worker 地址")
}

/// 按地址选择 Agent：回环强制直连，非回环走系统代理但禁用自动重定向。
pub(crate) fn agent_for_url(base_url: &str) -> ureq::Agent {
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

/// 就绪探测专用短超时 Agent（连接 3s / 读取 5s，禁用重定向）。
pub(crate) fn readiness_agent(base_url: &str) -> ureq::Agent {
    let connect = Duration::from_secs(3);
    let read = Duration::from_secs(5);
    if is_loopback_url(base_url) {
        crate::net::direct_agent_with_timeouts(connect, read, 0)
    } else {
        crate::net::agent_with_timeouts(connect, read, 0)
    }
}

/// 把 API 相对路径拼到基址的 `/client/v4` 根下（基址已含 `/client/v4` 时不重复拼）。
pub(crate) fn api_url(base: &str, path: &str) -> String {
    let root = base.trim_end_matches('/');
    let path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    if root.ends_with("/client/v4") {
        format!("{root}{path}")
    } else {
        format!("{root}/client/v4{path}")
    }
}

/// 发送单次 HTTP 请求；任何传输/读取失败统一返回 `Err(())`（由调用方映射为 `Network`）。
pub(crate) fn send(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    bearer: Option<&str>,
    content_type: Option<&str>,
    body: Option<&[u8]>,
) -> Result<HttpResponse, ()> {
    let mut request = agent.request(method, url);
    if let Some(token) = bearer {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    if let Some(value) = content_type {
        request = request.set("Content-Type", value);
    }
    let result = match body {
        Some(bytes) => request.send_bytes(bytes),
        None => request.call(),
    };
    let response = match result {
        Ok(response) => response,
        Err(ureq::Error::Status(_, response)) => response,
        Err(ureq::Error::Transport(_)) => return Err(()),
    };
    let status = response.status();
    let mut bytes = Vec::new();
    if method != "HEAD" {
        let mut reader = response.into_reader().take(MAX_API_RESPONSE_BYTES + 1);
        reader.read_to_end(&mut bytes).map_err(|_| ())?;
        if bytes.len() as u64 > MAX_API_RESPONSE_BYTES {
            return Err(());
        }
    }
    Ok(HttpResponse { status, body: bytes })
}

/// 解析 Cloudflare API 信封（容错：非 JSON 响应仍返回状态码，不携带原文）。
pub(crate) fn parse_envelope(response: &HttpResponse) -> CfEnvelope {
    let value = serde_json::from_slice::<Value>(&response.body).ok();
    let mut parsed = false;
    let mut success = false;
    let mut result = Value::Null;
    let mut result_info = None;
    let mut error_codes = Vec::new();
    let mut error_texts = Vec::new();
    if let Some(object) = value.as_ref().and_then(Value::as_object) {
        parsed = true;
        success = object.get("success").and_then(Value::as_bool).unwrap_or(false);
        result = object.get("result").cloned().unwrap_or(Value::Null);
        result_info = object.get("result_info").cloned();
        if let Some(errors) = object.get("errors").and_then(Value::as_array) {
            for item in errors {
                if let Some(code) = item.get("code").and_then(Value::as_u64) {
                    if let Ok(code) = u32::try_from(code) {
                        error_codes.push(code);
                    }
                }
                if let Some(message) = item.get("message").and_then(Value::as_str) {
                    error_texts.push(message.to_string());
                }
            }
        }
    }
    CfEnvelope {
        status: response.status,
        ok_status: (200..300).contains(&response.status),
        parsed,
        success,
        result,
        result_info,
        error_codes,
        error_texts,
    }
}

/// Cloudflare 鉴权/令牌错误码（错误消息不进入文案）。
fn is_token_error_code(code: u32) -> bool {
    matches!(code, 1000 | 10000 | 9109)
}

/// 信封是否表现为令牌无效（401/403 或令牌错误码）。
pub(crate) fn is_token_failure(envelope: &CfEnvelope) -> bool {
    envelope.status == 401
        || envelope.status == 403
        || envelope.error_codes.iter().any(|code| is_token_error_code(*code))
}

/// R2 探测的认证失败判定：HTTP 401 或令牌错误码（1000/10000/9109）。
///
/// 403 在 R2 端点通常表示「R2 未开通/无权限」，属于可回落 Blobs DO 的非认证
/// 失败；只有同时携带令牌错误码才升级为认证失败。
pub(crate) fn is_r2_auth_failure(envelope: &CfEnvelope) -> bool {
    envelope.status == 401 || envelope.error_codes.iter().any(|code| is_token_error_code(*code))
}

/// 错误文本是否提示迁移/类已应用——用于 Worker 重传时去掉 migrations 重试一次。
///
/// 真实 Cloudflare 在 Worker/D1 已存在时携带 migrations 重传会返回 HTTP 412 /
/// 错误码 10079（文案不含既有匹配词），同样视为「迁移已应用」。
pub(crate) fn looks_migration_already_applied(envelope: &CfEnvelope) -> bool {
    if envelope.error_codes.contains(&10079) {
        return true;
    }
    envelope.error_texts.iter().any(|text| {
        let lower = text.to_ascii_lowercase();
        lower.contains("already been applied")
            || (lower.contains("migration")
                && (lower.contains("already")
                    || lower.contains("exists")
                    || lower.contains("duplicate")
                    || lower.contains("applied")))
            || (lower.contains("class") && lower.contains("already exists"))
    })
}

fn token_invalid(status: u16) -> DeployError {
    DeployError::new(
        DeployErrorKind::TokenInvalid,
        format!("Cloudflare API 令牌无效（HTTP {status}）。"),
    )
}

/// 把失败信封归类为 [`DeployError`]；只带状态码与数字错误码。
pub(crate) fn classify_failure(envelope: &CfEnvelope) -> DeployError {
    let code = envelope.error_codes.first().copied();
    if envelope.status == 401
        || envelope.status == 403
        || code.is_some_and(is_token_error_code)
    {
        return token_invalid(envelope.status);
    }
    if (300..=399).contains(&envelope.status)
        || envelope.status == 408
        || envelope.status == 429
        || envelope.status >= 500
    {
        return DeployError::new(
            DeployErrorKind::Api {
                status: envelope.status,
                code,
            },
            format!("Cloudflare API 暂时不可用（HTTP {}）。", envelope.status),
        );
    }
    if envelope.ok_status && !envelope.parsed {
        return DeployError::new(
            DeployErrorKind::Protocol("Cloudflare API 响应格式非法".to_string()),
            "Cloudflare API 返回了无法解析的响应。",
        );
    }
    DeployError::new(
        DeployErrorKind::Api {
            status: envelope.status,
            code,
        },
        format!("Cloudflare API 请求被拒绝（HTTP {}）。", envelope.status),
    )
}

/// 要求信封成功并返回 `result`；失败按 [`classify_failure`] 分类。
pub(crate) fn expect_success(envelope: &CfEnvelope) -> Result<Value, DeployError> {
    if envelope.ok_status && envelope.parsed && envelope.success {
        return Ok(envelope.result.clone());
    }
    Err(classify_failure(envelope))
}

/// 校验 `/user/tokens/verify`：`result.status == "active"` 才算有效；
/// 401/403、`success:false` 或非 active 均归为 [`DeployErrorKind::TokenInvalid`]。
pub(crate) fn expect_token_active(envelope: &CfEnvelope) -> Result<(), DeployError> {
    if envelope.status == 401 || envelope.status == 403 {
        return Err(token_invalid(envelope.status));
    }
    if (300..=399).contains(&envelope.status)
        || envelope.status == 408
        || envelope.status == 429
        || envelope.status >= 500
    {
        return Err(classify_failure(envelope));
    }
    if !envelope.parsed {
        if envelope.ok_status {
            return Err(DeployError::new(
                DeployErrorKind::Protocol("令牌校验响应格式非法".to_string()),
                "Cloudflare 令牌校验响应无法解析。",
            ));
        }
        return Err(token_invalid(envelope.status));
    }
    if !envelope.success {
        return Err(token_invalid(envelope.status));
    }
    let status = envelope
        .result
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("");
    if status == "active" {
        Ok(())
    } else {
        Err(token_invalid(envelope.status))
    }
}

/// 从数组型 `result` 中取列表（`result` 必须为数组，否则返回空切片）。
pub(crate) fn result_items(result: &Value) -> &[Value] {
    result.as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// R2 桶列表形状兼容：真实 Cloudflare v4 返回 `result: { buckets: [...] }`，
/// 部分兼容端点/旧 stub 返回 `result: [...]`；两种形状都取桶数组。
pub(crate) fn r2_bucket_items(result: &Value) -> &[Value] {
    if let Some(items) = result.as_array() {
        return items;
    }
    result
        .get("buckets")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// 读取对象字段的字符串（非字符串为空）。
pub(crate) fn string_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// `result` 中是否恰好包含某名称的条目（按指定名称字段匹配，返回该条目）。
pub(crate) fn find_named<'a>(items: &'a [Value], name: &str, field: &str) -> Option<&'a Value> {
    items
        .iter()
        .find(|item| string_field(item, field) == Some(name))
}

/// 错误文本是否表示「对象/表/迁移已存在」——用于幂等容错（不进入任何文案）。
pub(crate) fn looks_already_exists(envelope: &CfEnvelope) -> bool {
    envelope.error_texts.iter().any(|text| {
        let lower = text.to_ascii_lowercase();
        lower.contains("already exists")
            || lower.contains("already been applied")
            || lower.contains("duplicate column")
            || lower.contains("already owned")
            || lower.contains("already in use")
    })
}

/// multipart 的一个 part。
pub(crate) struct MultipartPart<'a> {
    /// 表单字段名（Worker 模块为模块路径名）。
    pub name: &'a str,
    /// 可选 `filename`（模块 part 必须携带模块路径，metadata part 不带）。
    pub filename: Option<&'a str>,
    /// part 的 `Content-Type`。
    pub content_type: &'a str,
    /// part 原始字节。
    pub bytes: &'a [u8],
}

/// 组装 `multipart/form-data` 请求体（标准 CRLF 边界；不引入第三方依赖）。
pub(crate) fn build_multipart(boundary: &str, parts: &[MultipartPart<'_>]) -> Vec<u8> {
    let mut body = Vec::new();
    for part in parts {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        let disposition = match part.filename {
            Some(filename) => format!(
                "Content-Disposition: form-data; name=\"{}\"; filename=\"{filename}\"\r\n",
                part.name
            ),
            None => format!(
                "Content-Disposition: form-data; name=\"{}\"\r\n",
                part.name
            ),
        };
        body.extend_from_slice(disposition.as_bytes());
        body.extend_from_slice(format!("Content-Type: {}\r\n\r\n", part.content_type).as_bytes());
        body.extend_from_slice(part.bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

/// 令牌/名称等配置文本只允许不含空白与控制字符的可见 ASCII。
pub(crate) fn validate_secret_text(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("不能为空。".to_string());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("包含非法空白或控制字符。".to_string());
    }
    Ok(trimmed.to_string())
}

/// 主机标签（Worker 名/子域标签）：ASCII 字母数字与 `-`，不以 `-` 开头或结尾。
pub(crate) fn is_valid_host_label(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 63
        && !value.starts_with('-')
        && !value.ends_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

/// 名称校验（D1 数据库名、R2 桶名等）：非空、无空白/控制字符与 URL 保留字符。
pub(crate) fn is_safe_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
        })
}

/// 路径片段校验（D1 uuid 等）：只允许 ASCII 字母数字与 `-`/`_`。
pub(crate) fn is_safe_path_segment(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}
