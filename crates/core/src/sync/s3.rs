//! S3 兼容对象存储后端：AWS Signature Version 4 + `ureq`。
//!
//! 按 S3 协议支持 path-style 与 virtual-host 寻址、自定义 region / 前缀与
//! 临时凭据（`x-amz-security-token`）；目前只在隔离的本机 MinIO 上实测，
//! 其他 S3 兼容实现未实测、不作兼容承诺。
//! 非回环端点必须使用 HTTPS，并复用统一代理出口；回环端点仅用于本机 MinIO 与
//! 测试，允许明文并强制直连。重定向一律不跟随，避免把签名凭据转发到其他源。
//!
//! 条件发布严格依赖规范强 ETag 条件头（`If-None-Match: *` / `If-Match`）：
//! 弱验证器、通配符或非法 ETag 一律拒绝，绝不改写成强 ETag；条件不成立返回
//! [`ConditionalPut::Conflict`] 且不覆盖；服务端不支持条件写入时明确返回错误，
//! 绝不退化为无条件覆盖。连接检查与目录读取只发送只读请求。

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use chrono::Utc;
use url::{Host, Url};

use crate::api::{CloudSyncLibraryEntry, CloudSyncLibraryList, CloudSyncTarget, CoreError, Result};
use crate::net;
use crate::sync::storage::{
    BoundedAttempt, BoundedObject, BoundedRead, ConditionalPut, PROBE_HTTP_TIMEOUT,
    PROBE_OBJECT_BYTES, SyncStorage, VersionedBytes, parse_retry_after, read_bounded_http_body,
    read_prefix, validate_key,
};

mod sigv4;
mod xml;

use sigv4::{SignRequest, authorization, canonical_query, encode_path, encode_segment, sha256_hex};

const DEFAULT_PREFIX: &str = "fullfold";
const DEFAULT_REGION: &str = "auto";
const MAX_ATTEMPTS: usize = 3;
const BASE_RETRY_DELAY_MS: u64 = 100;
const MAX_RETRY_DELAY: Duration = Duration::from_secs(5);
const MAX_OBJECT_BYTES: u64 = 256 * 1024 * 1024;
const MAX_XML_BYTES: u64 = 8 * 1024 * 1024;
/// 非成功 S3 响应诊断正文的固定上限：用于识别 `ExpiredToken`/`AccessDenied`/
/// `NoSuchBucket`/`NoSuchKey` 等协议错误码；实际读取同时受本次共享剩余字节封顶
/// 并计入同一计量，余额不足以可靠分类时延期重试，不截断误判也不读取整包。
const ERROR_BODY_MAX_BYTES: u64 = 16 * 1024;
const MAX_LIST_PAGES: usize = 100_000;
const CONTENT_TYPE_OCTET: &str = "application/octet-stream";

/// S3 兼容存储配置。
///
/// `Debug` 输出会隐藏 Access Key、Secret Key 与会话令牌。
#[derive(Clone, PartialEq, Eq)]
pub struct S3Config {
    /// 服务端点（仅 `http://` 或 `https://`，不能带用户信息、查询串或锚点）。
    pub endpoint: String,
    /// 存储桶名称。
    pub bucket: String,
    /// 区域名（空值回退 `auto`）。
    pub region: String,
    /// 同步对象前缀（去首尾 `/`，空值回退 `fullfold`）。
    pub prefix: String,
    /// 访问密钥 ID。
    pub access_key_id: String,
    /// 访问密钥（Secret Key）。
    pub secret_key: String,
    /// 可选临时凭据会话令牌（STS / AssumeRole 等）。
    pub session_token: Option<String>,
    /// 显式指定寻址方式：`Some(true)` 为 path-style，`Some(false)` 为 virtual-host；
    /// `None` 按端点自动选择。
    pub path_style: Option<bool>,
}

impl Default for S3Config {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            bucket: String::new(),
            region: DEFAULT_REGION.to_string(),
            prefix: DEFAULT_PREFIX.to_string(),
            access_key_id: String::new(),
            secret_key: String::new(),
            session_token: None,
            path_style: None,
        }
    }
}

impl S3Config {
    /// 以端点、桶名、区域与静态凭据构造配置；前缀默认 `fullfold`。
    pub fn new(
        endpoint: impl Into<String>,
        bucket: impl Into<String>,
        region: impl Into<String>,
        access_key_id: impl Into<String>,
        secret_key: impl Into<String>,
    ) -> Self {
        Self {
            endpoint: endpoint.into(),
            bucket: bucket.into(),
            region: region.into(),
            access_key_id: access_key_id.into(),
            secret_key: secret_key.into(),
            ..Self::default()
        }
    }

    /// 设置区域。
    pub fn with_region(mut self, region: impl Into<String>) -> Self {
        self.region = region.into();
        self
    }

    /// 设置同步前缀。
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = prefix.into();
        self
    }

    /// 设置临时凭据会话令牌。
    pub fn with_session_token(mut self, token: impl Into<String>) -> Self {
        self.session_token = Some(token.into());
        self
    }

    /// 显式指定寻址方式。
    pub fn with_path_style(mut self, path_style: bool) -> Self {
        self.path_style = Some(path_style);
        self
    }

    /// Validate the storage location without constructing a client or using credentials.
    pub fn validate_location(mut self) -> Result<()> {
        normalize_location_fields(&mut self)?;
        normalize_location_endpoint(&mut self)?;
        Ok(())
    }
}

impl fmt::Debug for S3Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("S3Config")
            .field("endpoint", &self.endpoint)
            .field("bucket", &self.bucket)
            .field("region", &self.region)
            .field("prefix", &self.prefix)
            .field("access_key_id", &"<redacted>")
            .field("secret_key", &"<redacted>")
            .field(
                "session_token",
                &self.session_token.as_ref().map(|_| "<redacted>"),
            )
            .field("path_style", &self.path_style)
            .finish()
    }
}

#[derive(Clone, Debug)]
struct Endpoint {
    scheme: String,
    host_header: String,
    path_style: bool,
    base_path: String,
    bucket: String,
    prefix: String,
    loopback: bool,
}

impl Endpoint {
    fn bucket_path(&self) -> String {
        let mut path = self.base_path.clone();
        path.push('/');
        if self.path_style {
            path.push_str(&encode_segment(&self.bucket));
        }
        path
    }

    fn object_path(&self, relative_key: &str) -> String {
        let full_key = if self.prefix.is_empty() {
            relative_key.to_string()
        } else {
            format!("{}/{}", self.prefix, relative_key)
        };
        let mut path = self.base_path.clone();
        path.push('/');
        if self.path_style {
            path.push_str(&encode_segment(&self.bucket));
            path.push('/');
        }
        path.push_str(&encode_path(&full_key));
        path
    }
}

fn config_error(message: impl Into<String>) -> CoreError {
    CoreError::Unsupported(format!("S3 配置无效：{}", message.into()))
}

fn is_loopback_host(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(host)) => {
            let lower = host.to_ascii_lowercase();
            lower == "localhost" || lower.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Return the effective object prefix used for requests.
pub fn normalize_prefix(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Ok(DEFAULT_PREFIX.to_string());
    }
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(config_error("同步前缀不能包含空段、`.` 或 `..`"));
        }
        if segment
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\\' | '?' | '#'))
        {
            return Err(config_error("同步前缀包含非法字符"));
        }
    }
    Ok(trimmed.to_string())
}

fn validate_access_key(value: &str) -> Result<()> {
    if value.is_empty()
        || !value.is_ascii()
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b',' | b'"' | b'\\'))
    {
        return Err(config_error("Access Key ID 不能为空且不能含空白或非法字符"));
    }
    Ok(())
}

fn validate_secret_key(value: &str) -> Result<()> {
    if value.is_empty() || value.chars().any(|ch| ch.is_control()) {
        return Err(config_error("Secret Key 不能为空且不能含控制字符"));
    }
    Ok(())
}

fn validate_session_token(token: Option<String>) -> Result<Option<String>> {
    let Some(raw) = token else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if !trimmed.is_ascii()
        || !trimmed
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b'"' && byte != b'\\')
    {
        return Err(config_error("临时凭据会话令牌含非法字符"));
    }
    Ok(Some(trimmed.to_string()))
}

fn resolve_endpoint(config: &S3Config) -> Result<Endpoint> {
    let url = Url::parse(&config.endpoint).map_err(|_| config_error("Endpoint 不是合法 URL"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(config_error("Endpoint 必须以 http:// 或 https:// 开头"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(config_error("Endpoint 不能包含用户名或密码"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(config_error("Endpoint 不能带查询参数或锚点"));
    }
    let loopback = is_loopback_host(&url);
    if url.scheme() == "http" && !loopback {
        return Err(config_error(
            "非本机回环端点必须使用 https://，仅回环地址允许 http://",
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| config_error("Endpoint 缺少主机名"))?
        .to_string();
    if url.path().chars().any(|ch| ch.is_control() || ch == '\\') {
        return Err(config_error("Endpoint 路径含非法字符"));
    }
    let bucket = config.bucket.clone();
    if bucket.is_empty()
        || bucket.len() > 255
        || !bucket
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(config_error(
            "存储桶名称不能为空且只能包含字母、数字、`.`、`_`、`-`",
        ));
    }
    let host_lower = host.to_ascii_lowercase();
    let bucket_dns_safe = bucket
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'));
    let path_style = match config.path_style {
        Some(forced) => forced,
        None => {
            loopback
                || url.port().is_some()
                || host_lower.ends_with(".r2.cloudflarestorage.com")
                || !bucket_dns_safe
        }
    };
    let final_host = if path_style {
        host
    } else {
        let bucket_lower = bucket.to_ascii_lowercase();
        if host_lower.starts_with(&format!("{bucket_lower}.")) {
            host
        } else {
            format!("{bucket}.{host}")
        }
    };
    let port = url
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    let host_header = format!("{final_host}{port}");
    let base_trimmed = url.path().trim_end_matches('/');
    let base_path = if base_trimmed.is_empty() {
        String::new()
    } else {
        base_trimmed.to_string()
    };
    Ok(Endpoint {
        scheme: url.scheme().to_string(),
        host_header,
        path_style,
        base_path,
        bucket,
        prefix: config.prefix.clone(),
        loopback,
    })
}

fn normalize_location_fields(config: &mut S3Config) -> Result<()> {
    config.endpoint = config.endpoint.trim().to_string();
    config.bucket = config.bucket.trim().to_string();
    config.region = config.region.trim().to_string();
    if config.region.is_empty() {
        config.region = DEFAULT_REGION.to_string();
    }
    if !config
        .region
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(config_error("区域名含非法字符"));
    }
    Ok(())
}

fn normalize_location_endpoint(config: &mut S3Config) -> Result<Endpoint> {
    config.prefix = normalize_prefix(&config.prefix)?;
    resolve_endpoint(config)
}

fn normalize_config(mut config: S3Config) -> Result<(S3Config, Endpoint)> {
    normalize_location_fields(&mut config)?;
    config.access_key_id = config.access_key_id.trim().to_string();
    validate_access_key(&config.access_key_id)?;
    validate_secret_key(&config.secret_key)?;
    config.session_token = validate_session_token(config.session_token)?;
    let endpoint = normalize_location_endpoint(&mut config)?;
    Ok((config, endpoint))
}

/// 按显式前缀构造存储；空前缀表示存储桶/范围根目录（仅用于发现结果中的 direct-root 与高级范围）。
fn normalize_config_with_prefix(
    mut config: S3Config,
    explicit_prefix: Option<&str>,
) -> Result<(S3Config, Endpoint)> {
    normalize_location_fields(&mut config)?;
    config.access_key_id = config.access_key_id.trim().to_string();
    validate_access_key(&config.access_key_id)?;
    validate_secret_key(&config.secret_key)?;
    config.session_token = validate_session_token(config.session_token)?;
    config.prefix = match explicit_prefix {
        Some(raw) => {
            if raw.is_empty() {
                String::new()
            } else {
                normalize_prefix(raw)?
            }
        }
        None => normalize_prefix(&config.prefix)?,
    };
    let endpoint = resolve_endpoint(&config)?;
    Ok((config, endpoint))
}

/// S3 兼容远端实现；`Debug` 输出脱敏，不包含凭据。
#[derive(Clone)]
pub struct S3Storage {
    config: S3Config,
    endpoint: Endpoint,
    agent: ureq::Agent,
    probe_cancel: Option<Arc<AtomicBool>>,
}

impl fmt::Debug for S3Storage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("S3Storage")
            .field("config", &self.config)
            .field("endpoint", &self.endpoint)
            .finish()
    }
}

struct RawResponse {
    status: u16,
    etag: Option<String>,
    retry_after: Option<Duration>,
    body: Vec<u8>,
    /// 成功响应声明长度超过硬上限，未读取正文。
    body_overflow: bool,
    /// 无声明长度的成功响应恰好读满本次预算上限，由调用方校验长度/哈希边界。
    limit_reached: bool,
    /// 错误响应诊断正文是否已完整读取（按声明长度或 EOF）。
    body_complete: bool,
    bytes_read: u64,
}

enum Fault {
    Network(&'static str),
    Auth,
    ClockSkew,
    Permission,
    BucketNotFound,
    NotFound,
    RateLimited,
    Quota,
    Server(u16),
    Protocol(String),
    Unsupported(String),
}

impl Fault {
    fn into_core(self) -> CoreError {
        match self {
            Self::Network(reason) => CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("S3 网络请求失败：{reason}"),
            )),
            Self::Auth => CoreError::cloud_sync_request(
                "S3 身份凭据无效、已过期或签名被拒绝".into(),
                std::io::ErrorKind::PermissionDenied,
                true,
                None,
            ),
            Self::ClockSkew => CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "S3 请求时间与本机时钟偏差过大，请校准系统时间",
            )),
            Self::Permission => CoreError::cloud_sync_request(
                "S3 凭据权限不足，无法执行该操作".into(),
                std::io::ErrorKind::PermissionDenied,
                false,
                None,
            ),
            Self::BucketNotFound => CoreError::NotFound("S3 存储桶不存在或无权访问".to_string()),
            Self::NotFound => CoreError::NotFound("S3 对象不存在".to_string()),
            Self::RateLimited => CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "S3 请求被限流，重试后仍未成功",
            )),
            Self::Quota => CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::StorageFull,
                "S3 存储配额不足",
            )),
            Self::Server(status) => CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                format!("S3 服务暂时不可用（HTTP {status}）"),
            )),
            Self::Protocol(detail) => CoreError::Corrupt(format!("S3 响应异常：{detail}")),
            Self::Unsupported(message) => CoreError::Unsupported(message),
        }
    }
}

struct RequestSpec<'a> {
    method: &'a str,
    path: String,
    query: &'a [(&'a str, &'a str)],
    body: &'a [u8],
    headers: &'a [(&'a str, &'a str)],
    max_body: u64,
    error_body_limit: u64,
    retry_transport: bool,
}

fn is_2xx(status: u16) -> bool {
    (200..300).contains(&status)
}

/// 完整对象读取与列举只接受 `200 OK`；`206 Partial Content` 等不得当成完整内容。
fn is_complete_read_status(status: u16) -> bool {
    status == 200
}

/// 写入只接受明确完成落盘的状态；`202 Accepted` 等中间成功状态不视为完成。
fn is_complete_write_status(status: u16) -> bool {
    matches!(status, 200 | 201 | 204)
}

fn is_retryable_status(status: u16) -> bool {
    matches!(status, 408 | 429 | 500 | 502 | 503 | 504)
}

fn backoff(attempt: usize) -> Duration {
    let millis = BASE_RETRY_DELAY_MS.saturating_mul(1u64 << attempt.min(8));
    Duration::from_millis(millis).min(MAX_RETRY_DELAY)
}

fn transport_reason(kind: ureq::ErrorKind) -> &'static str {
    match kind {
        ureq::ErrorKind::Dns => "域名解析失败",
        ureq::ErrorKind::ConnectionFailed => "无法连接服务端",
        ureq::ErrorKind::ProxyConnect | ureq::ErrorKind::ProxyUnauthorized => "代理连接失败",
        ureq::ErrorKind::InsecureRequestHttpsOnly => "需要 HTTPS 连接",
        ureq::ErrorKind::Io => "连接中断或超时",
        ureq::ErrorKind::BadStatus | ureq::ErrorKind::BadHeader => "响应格式异常",
        _ => "传输失败",
    }
}

/// 只接受规范强 ETag（`"..."`）；弱验证器（`W/...`）、通配符与非引号形式一律拒绝，
/// 绝不把不可用于 `If-Match` 的验证器改写成强 ETag。
fn parse_strong_etag(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "*" {
        return None;
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].eq_ignore_ascii_case(&b'w') && bytes[1] == b'/' {
        return None;
    }
    if trimmed.len() < 2 || !trimmed.starts_with('"') || !trimmed.ends_with('"') {
        return None;
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    if inner.is_empty()
        || inner == "*"
        || !inner
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'"' | b','))
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn sanitize_code(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || !trimmed
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn error_code(response: &RawResponse) -> Option<String> {
    xml::parse_error_code(&response.body).and_then(|code| sanitize_code(&code))
}

fn code_suffix(code: Option<&str>) -> String {
    match code {
        Some(code) => format!("（{code}）"),
        None => String::new(),
    }
}

fn classify_parts(
    status: u16,
    code: Option<&str>,
    retry_after: Option<Duration>,
) -> Fault {
    match code.unwrap_or("") {
        "NoSuchBucket" => return Fault::BucketNotFound,
        "NoSuchKey" => return Fault::NotFound,
        "InvalidAccessKeyId"
        | "SignatureDoesNotMatch"
        | "AuthorizationHeaderMalformed"
        | "ExpiredToken"
        | "InvalidToken"
        | "TokenRefreshRequired"
        | "InvalidSecurity" => return Fault::Auth,
        "RequestTimeTooSkewed" | "RequestExpired" => return Fault::ClockSkew,
        "AccessDenied" | "AllAccessDisabled" | "AccountProblem" => {
            return Fault::Permission;
        }
        "SlowDown"
        | "RequestLimitExceeded"
        | "TooManyRequests"
        | "Throttling"
        | "ThrottlingException" => return Fault::RateLimited,
        "QuotaExceeded" | "StorageQuotaExceeded" | "InsufficientStorage" => {
            return Fault::Quota;
        }
        _ => {}
    }
    match status {
        300..=399 => Fault::Protocol(format!("HTTP {status} 重定向被拒绝")),
        401 => Fault::Auth,
        403 => Fault::Permission,
        404 => Fault::BucketNotFound,
        429 => Fault::RateLimited,
        501 => Fault::Unsupported("S3 服务端不支持该操作（HTTP 501）".to_string()),
        503 if code == Some("SlowDown") || retry_after.is_some() => Fault::RateLimited,
        507 => Fault::Quota,
        500..=599 => Fault::Server(status),
        _ => Fault::Protocol(format!("HTTP {status}{}", code_suffix(code))),
    }
}

fn classify_response(response: &RawResponse) -> Fault {
    let code = error_code(response);
    classify_parts(
        response.status,
        code.as_deref(),
        response.retry_after,
    )
}

fn validate_list_prefix(prefix: &str) -> Result<()> {
    if prefix.is_empty() {
        return Ok(());
    }
    let trimmed = prefix.strip_suffix('/').unwrap_or(prefix);
    if trimmed.is_empty() {
        return Err(CoreError::Corrupt(format!("远端前缀非法：{prefix}")));
    }
    validate_key(trimmed)?;
    if prefix.ends_with("//") {
        return Err(CoreError::Corrupt(format!("远端前缀非法：{prefix}")));
    }
    Ok(())
}

/// S3 目标前缀的只读检查结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum S3DirectoryState {
    /// 前缀下没有任何对象。
    Empty,
    /// 前缀下已有对象（可能包含库头或其他占用对象）。
    NonEmpty,
}

impl S3Storage {
    /// 只读检查配置前缀下是否已有对象；不会创建任何对象或桶。
    ///
    /// 先用 `max-keys=1` 检查 `<prefix>/` 下是否有子对象，再单独检查恰好占用前缀名
    /// （无尾斜杠）的对象；同名前缀兄弟目录（如 `fullfolder/`）不算占用。
    pub(crate) fn inspect_prefix(&self) -> Result<S3DirectoryState> {
        let full_prefix = if self.endpoint.prefix.is_empty() {
            String::new()
        } else {
            format!("{}/", self.endpoint.prefix)
        };
        let page = self.list_objects_page("", None, Some(1))?;
        for key in &page.keys {
            if !self.endpoint.prefix.is_empty() && key == &self.endpoint.prefix {
                return Ok(S3DirectoryState::NonEmpty);
            }
            if !key.starts_with(&full_prefix) {
                return Err(CoreError::Corrupt(
                    "S3 列举返回了配置前缀之外的对象".to_string(),
                ));
            }
        }
        if !page.keys.is_empty() {
            return Ok(S3DirectoryState::NonEmpty);
        }
        let prefix_param = self.endpoint.prefix.as_str();
        let params: Vec<(&str, &str)> = vec![
            ("list-type", "2"),
            ("prefix", prefix_param),
            ("max-keys", "1"),
        ];
        let response = self.execute(&RequestSpec {
            method: "GET",
            path: self.endpoint.bucket_path(),
            query: &params,
            body: &[],
            headers: &[],
            max_body: MAX_XML_BYTES,
            error_body_limit: ERROR_BODY_MAX_BYTES,
            retry_transport: true,
        })?;
        if response.status == 404 {
            let code = error_code(&response);
            if code.is_none() || code.as_deref() == Some("NoSuchBucket") {
                return Err(Fault::BucketNotFound.into_core());
            }
        }
        if !is_complete_read_status(response.status) {
            if is_2xx(response.status) {
                return Err(Fault::Protocol(
                    "列举只接受 HTTP 200，收到不完整响应".to_string(),
                )
                .into_core());
            }
            return Err(classify_response(&response).into_core());
        }
        let page = xml::parse_list_page(&response.body)?;
        if !self.endpoint.prefix.is_empty()
            && page
                .keys
                .iter()
                .any(|key| key == &self.endpoint.prefix)
        {
            return Ok(S3DirectoryState::NonEmpty);
        }
        // 空列表时再只读一次库头，避免测试桩/旧响应只支持 header 的情况。
        if self.get_object("library.json")?.is_some() {
            return Ok(S3DirectoryState::NonEmpty);
        }
        Ok(S3DirectoryState::Empty)
    }

    fn scoped_prefix_storage(&self, prefix: &str) -> Self {
        let mut config = self.config.clone();
        config.prefix = prefix.to_string();
        let mut endpoint = self.endpoint.clone();
        endpoint.prefix = prefix.to_string();
        Self {
            config,
            endpoint,
            agent: self.agent.clone(),
            probe_cancel: self.probe_cancel.clone(),
        }
    }

    fn check_discovery_cancel(&self) -> Result<()> {
        if self
            .probe_cancel
            .as_ref()
            .is_some_and(|cancel| cancel.load(Ordering::SeqCst))
        {
            return Err(CoreError::Canceled);
        }
        Ok(())
    }

    fn read_library_header_bounded(
        &self,
    ) -> Result<crate::sync::discovery::LibraryHeaderRead> {
        use crate::sync::discovery::LibraryHeaderRead;
        let attempt = SyncStorage::get_bounded_with_usage(
            self,
            "library.json",
            crate::sync::discovery::MAX_LIBRARY_HEADER_BYTES,
        );
        match attempt.outcome {
            Ok(BoundedObject::Found(bytes)) => Ok(match crate::sync::discovery::valid_library_id(&bytes) {
                Some(id) => LibraryHeaderRead::Valid(id),
                None => LibraryHeaderRead::Absent,
            }),
            Ok(BoundedObject::Missing | BoundedObject::TooLarge { .. }) => Ok(LibraryHeaderRead::Absent),
            Ok(BoundedObject::Deferred { .. }) => Ok(LibraryHeaderRead::Partial),
            Err(error) => Err(error),
        }
    }

    /// 只读发现当前配置根下一层的可用云端图库（不递归、不写对象）。
    pub(crate) fn discover_libraries(&self) -> Result<CloudSyncLibraryList> {
        let started = std::time::Instant::now();
        let scope = self.endpoint.prefix.clone();
        let query_prefix = self.query_prefix("");
        let mut truncated = false;
        let mut libraries = Vec::new();
        // S3 空前缀既有语义是默认 fullfold，不把桶根库当作可绑定目标；仅非空明确范围可检查范围自身库头。
        if !scope.is_empty() {
            let root_name = scope
                .rsplit('/')
                .next()
                .unwrap_or(scope.as_str())
                .to_string();
            match self.read_library_header_bounded() {
                Ok(crate::sync::discovery::LibraryHeaderRead::Valid(id)) => {
                    libraries.push(CloudSyncLibraryEntry {
                        name: root_name,
                        location: scope.clone(),
                        library_id: id,
                    });
                }
                Ok(crate::sync::discovery::LibraryHeaderRead::Absent) => {}
                Ok(crate::sync::discovery::LibraryHeaderRead::Partial) => {
                    truncated = true;
                }
                Err(error) if crate::sync::discovery::child_header_error_is_partial(&error) => {
                    truncated = true;
                }
                Err(error) => return Err(error),
            }
        }
        let mut prefixes: Vec<String> = Vec::new();
        let mut token: Option<String> = None;
        let mut previous_token: Option<String> = None;
        let mut pages = 0usize;
        loop {
            if pages >= crate::sync::discovery::MAX_LIBRARY_LIST_PAGES {
                truncated = true;
                break;
            }
            self.check_discovery_cancel()?;
            if started.elapsed() >= crate::sync::discovery::MAX_LIBRARY_DISCOVERY_DURATION {
                truncated = true;
                break;
            }
            pages += 1;
            let page = self.list_objects_page_with_delimiter("", token.as_deref(), None, Some("/"))?;
            for raw_prefix in page.common_prefixes {
                if !raw_prefix.starts_with(&query_prefix) || !raw_prefix.ends_with('/') {
                    return Err(CoreError::Corrupt(
                        "S3 列举返回了范围之外的目录前缀".to_string(),
                    ));
                }
                let relative = &raw_prefix[query_prefix.len()..];
                let Some(segment) = crate::sync::discovery::valid_scope_segment(relative) else {
                    truncated = true;
                    continue;
                };
                let full = if scope.is_empty() {
                    segment.to_string()
                } else {
                    format!("{scope}/{segment}")
                };
                if normalize_prefix(&full).ok().as_deref() != Some(full.as_str()) {
                    truncated = true;
                    continue;
                }
                if !prefixes.contains(&full) {
                    if prefixes.len() >= crate::sync::discovery::MAX_DIRECT_LIBRARY_CHILDREN {
                        truncated = true;
                        continue;
                    }
                    prefixes.push(full);
                }
            }
            if prefixes.len() >= crate::sync::discovery::MAX_DIRECT_LIBRARY_CHILDREN
                && page.is_truncated
            {
                truncated = true;
            }
            if !page.is_truncated {
                break;
            }
            let Some(next) = page.next_token.filter(|value| !value.is_empty()) else {
                return Err(CoreError::Corrupt("S3 列举响应缺少续页令牌".to_string()));
            };
            if previous_token.as_deref() == Some(next.as_str()) {
                return Err(CoreError::Corrupt("S3 列举续页令牌重复".to_string()));
            }
            previous_token = Some(next.clone());
            token = Some(next);
        }
        prefixes.sort();
        for location in prefixes {
            self.check_discovery_cancel()?;
            if started.elapsed() >= crate::sync::discovery::MAX_LIBRARY_DISCOVERY_DURATION {
                truncated = true;
                break;
            }
            let Some(name) = location.rsplit('/').next().map(str::to_string) else {
                continue;
            };
            let child = self.scoped_prefix_storage(&location);
            match child.read_library_header_bounded() {
                Ok(crate::sync::discovery::LibraryHeaderRead::Valid(id)) => {
                    libraries.push(CloudSyncLibraryEntry {
                        name,
                        location,
                        library_id: id,
                    });
                }
                Ok(crate::sync::discovery::LibraryHeaderRead::Absent) => {}
                Ok(crate::sync::discovery::LibraryHeaderRead::Partial) => {
                    truncated = true;
                }
                Err(error) if crate::sync::discovery::child_header_error_is_partial(&error) => {
                    truncated = true;
                }
                Err(error) => return Err(error),
            }
        }
        libraries.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.location.cmp(&b.location))
        });
        Ok(CloudSyncLibraryList {
            libraries,
            truncated,
        })
    }

    /// 校验配置并构造后端。
    ///
    /// 默认使用 HTTPS，仅本机回环端点允许 `http://`；回环端点强制直连，
    /// 非回环端点复用核心统一代理出口，全部请求禁止自动跟随重定向。
    pub fn new(config: S3Config) -> Result<Self> {
        let (config, endpoint) = normalize_config(config)?;
        let agent = if endpoint.loopback {
            net::direct_agent_with_timeouts(net::CONNECT_TIMEOUT, net::READ_TIMEOUT, 0)
        } else {
            net::agent_with_timeouts(net::CONNECT_TIMEOUT, net::READ_TIMEOUT, 0)
        };
        Ok(Self {
            config,
            endpoint,
            agent,
            probe_cancel: None,
        })
    }

    /// 构造只读发现用的探测存储，绑定取消令牌与探测超时。
    pub(crate) fn for_discovery(
        target: &CloudSyncTarget,
        scope: &str,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self> {
        let region = target.region.trim();
        let config = S3Config {
            endpoint: target.endpoint.clone(),
            bucket: target.bucket.clone(),
            region: if region.is_empty() { "auto" } else { region }.to_string(),
            prefix: String::new(),
            access_key_id: target.username.clone(),
            secret_key: target.secret.clone(),
            session_token: target.session_token.clone(),
            path_style: target.path_style,
        };
        let (config, endpoint) = normalize_config_with_prefix(config, Some(scope))?;
        let agent = if endpoint.loopback {
            net::direct_agent_with_timeouts(PROBE_HTTP_TIMEOUT, PROBE_HTTP_TIMEOUT, 0)
        } else {
            net::agent_with_timeouts(PROBE_HTTP_TIMEOUT, PROBE_HTTP_TIMEOUT, 0)
        };
        Ok(Self {
            config,
            endpoint,
            agent,
            probe_cancel: Some(cancel),
        })
    }

    pub(crate) fn for_probe(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.agent = if self.endpoint.loopback {
            net::direct_agent_with_timeouts(PROBE_HTTP_TIMEOUT, PROBE_HTTP_TIMEOUT, 0)
        } else {
            net::agent_with_timeouts(PROBE_HTTP_TIMEOUT, PROBE_HTTP_TIMEOUT, 0)
        };
        self.probe_cancel = Some(cancel);
        self
    }

    /// 归一化后的只读配置（`Debug` 脱敏）。
    pub fn config(&self) -> &S3Config {
        &self.config
    }

    /// 只读连接检查：列桶（`max-keys=0`）并尝试读取 `library.json`（缺失视为正常）。
    ///
    /// 只发送 GET 请求，绝不创建桶、写对象、写探针或修改任何远端内容。
    pub fn test_connection(&self) -> Result<()> {
        self.list_objects_page("", None, Some(0))?;
        self.get_object("library.json")?;
        Ok(())
    }

    fn send_once(
        &self,
        spec: &RequestSpec<'_>,
    ) -> std::result::Result<RawResponse, (Fault, u64)> {
        let canonical_query = canonical_query(spec.query);
        let payload_sha = sha256_hex(spec.body);
        let amz_date = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let mut extra: Vec<(&str, &str)> = spec.headers.to_vec();
        if let Some(token) = self.config.session_token.as_deref() {
            extra.push(("x-amz-security-token", token));
        }
        let auth = authorization(&SignRequest {
            method: spec.method,
            canonical_uri: &spec.path,
            canonical_query: &canonical_query,
            host: &self.endpoint.host_header,
            payload_sha256: &payload_sha,
            amz_date: &amz_date,
            region: &self.config.region,
            access_key_id: &self.config.access_key_id,
            secret_key: &self.config.secret_key,
            extra_headers: &extra,
        });
        let mut url = format!(
            "{}://{}{}",
            self.endpoint.scheme, self.endpoint.host_header, spec.path
        );
        if !canonical_query.is_empty() {
            url.push('?');
            url.push_str(&canonical_query);
        }
        let mut request = self.agent.request(spec.method, &url);
        if self.probe_cancel.is_some() {
            request = request.timeout(PROBE_HTTP_TIMEOUT);
        }
        for (name, value) in spec.headers {
            request = request.set(name, value);
        }
        if let Some(token) = self.config.session_token.as_deref() {
            request = request.set("x-amz-security-token", token);
        }
        request = request
            .set("x-amz-date", &amz_date)
            .set("x-amz-content-sha256", &payload_sha)
            .set("Authorization", &auth);
        let result = if matches!(spec.method, "GET" | "HEAD") {
            request.call()
        } else {
            request.send_bytes(spec.body)
        };
        let response = match result {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(ureq::Error::Transport(error)) => {
                return Err((Fault::Network(transport_reason(error.kind())), 0));
            }
        };
        let status = response.status();
        let etag = response.header("etag").map(str::to_string);
        let retry_after = response.header("retry-after").and_then(parse_retry_after);
        let mut body = Vec::new();
        let mut body_overflow = false;
        let mut limit_reached = false;
        let mut body_complete = spec.method == "HEAD";
        let mut bytes_read = 0u64;
        if spec.method != "HEAD" {
            let content_length = response
                .header("content-length")
                .and_then(|value| value.trim().parse::<u64>().ok());
            let mut reader = response.into_reader();
            if is_2xx(status) {
                // 成功对象严格按调用方给出的硬上限读取；声明超限时连正文都不读。
                let read = read_bounded_http_body(&mut reader, spec.max_body, content_length);
                bytes_read = read.bytes_read;
                if read.io_error.is_some() {
                    return Err((Fault::Network("读取响应失败"), bytes_read));
                }
                if content_length.is_some() && !read.body_complete && !read.declared_overflow {
                    return Err((Fault::Network("读取响应失败"), bytes_read));
                }
                body = read.body;
                body_overflow = read.declared_overflow;
                limit_reached = read.limit_reached;
                body_complete = read.body_complete;
            } else {
                // 错误响应按本次可用共享余额与固定诊断上限读取前缀；不足时不截断分类。
                let read = read_prefix(&mut reader, spec.error_body_limit);
                bytes_read = read.bytes_read;
                if let Some(error) = read.io_error {
                    let _ = error;
                    return Err((Fault::Network("读取响应失败"), bytes_read));
                }
                body_complete = match content_length {
                    Some(length) => bytes_read == length,
                    None => read.eof,
                };
                body = read.body;
            }
        }
        Ok(RawResponse {
            status,
            etag,
            retry_after,
            body,
            body_overflow,
            limit_reached,
            body_complete,
            bytes_read,
        })
    }

    fn execute_raw(&self, spec: &RequestSpec<'_>) -> Result<RawResponse> {
        let max_attempts = if self.probe_cancel.is_some() { 1 } else { MAX_ATTEMPTS };
        let mut attempt = 0usize;
        loop {
            if self.probe_cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::SeqCst)) {
                return Err(CoreError::Canceled);
            }
            match self.send_once(spec) {
                Ok(response) => {
                    if is_retryable_status(response.status) {
                        let hint = response.retry_after;
                        if attempt + 1 < max_attempts && hint.is_none_or(|delay| delay <= MAX_RETRY_DELAY) {
                            let delay = hint.unwrap_or_else(|| backoff(attempt));
                            if !delay.is_zero() {
                                thread::sleep(delay);
                            }
                            attempt += 1;
                            continue;
                        }
                        if let Some(delay) = hint {
                            return Err(classify_response(&response)
                                .into_core()
                                .with_cloud_sync_retry_after(delay));
                        }
                    }
                    return Ok(response);
                }
                Err((Fault::Network(_), _)) if spec.retry_transport && attempt + 1 < max_attempts => {
                    thread::sleep(backoff(attempt));
                    attempt += 1;
                }
                Err((fault, _)) => return Err(fault.into_core()),
            }
        }
    }

    fn execute(&self, spec: &RequestSpec<'_>) -> Result<RawResponse> {
        let response = self.execute_raw(spec)?;
        if response.body_overflow || response.limit_reached {
            return Err(Fault::Protocol("响应体超过上限".to_string()).into_core());
        }
        Ok(response)
    }

    fn get_object_bounded(&self, key: &str, max_bytes: u64) -> Result<BoundedObject> {
        self.get_object_bounded_with_usage(key, max_bytes).outcome
    }

    fn get_object_bounded_accounted(&self, key: &str, max_bytes: u64) -> Result<BoundedRead> {
        let attempt = self.get_object_bounded_with_usage(key, max_bytes);
        match attempt.outcome {
            Ok(object) => Ok(BoundedRead {
                object,
                bytes_read: attempt.bytes_read,
            }),
            Err(error) => Err(error),
        }
    }

    fn get_object_bounded_with_usage(&self, key: &str, max_bytes: u64) -> BoundedAttempt {
        if let Err(error) = validate_key(key) {
            return BoundedAttempt {
                outcome: Err(error),
                bytes_read: 0,
            };
        }
        let cap = if self.probe_cancel.is_some() {
            PROBE_OBJECT_BYTES as u64
        } else {
            MAX_OBJECT_BYTES
        };
        let total_limit = max_bytes.min(cap);
        let path = self.endpoint.object_path(key);
        let mut spec = RequestSpec {
            method: "GET",
            path,
            query: &[],
            body: &[],
            headers: &[],
            max_body: total_limit,
            error_body_limit: total_limit.min(ERROR_BODY_MAX_BYTES),
            retry_transport: true,
        };
        let max_attempts = if self.probe_cancel.is_some() { 1 } else { MAX_ATTEMPTS };
        let mut attempt = 0usize;
        let mut consumed = 0u64;
        loop {
            if self.probe_cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::SeqCst)) {
                return BoundedAttempt {
                    outcome: Err(CoreError::Canceled),
                    bytes_read: consumed,
                };
            }
            let remaining = total_limit.saturating_sub(consumed);
            if remaining == 0 {
                return BoundedAttempt {
                    outcome: Ok(BoundedObject::Deferred { bytes_read: consumed }),
                    bytes_read: consumed,
                };
            }
            spec.max_body = remaining;
            spec.error_body_limit = remaining.min(ERROR_BODY_MAX_BYTES);
            let prior = consumed;
            match self.send_once(&spec) {
                Err((fault @ Fault::Network(_), bytes)) => {
                    consumed = consumed.saturating_add(bytes).min(total_limit);
                    let remaining_after = total_limit.saturating_sub(consumed);
                    if spec.retry_transport && attempt + 1 < max_attempts && remaining_after > 0 {
                        thread::sleep(backoff(attempt));
                        attempt += 1;
                        continue;
                    }
                    if consumed > 0 {
                        return BoundedAttempt {
                            outcome: Ok(BoundedObject::Deferred { bytes_read: consumed }),
                            bytes_read: consumed,
                        };
                    }
                    return BoundedAttempt {
                        outcome: Err(fault.into_core()),
                        bytes_read: consumed,
                    };
                }
                Err((fault, bytes)) => {
                    consumed = consumed.saturating_add(bytes).min(total_limit);
                    if consumed > 0 {
                        return BoundedAttempt {
                            outcome: Ok(BoundedObject::Deferred { bytes_read: consumed }),
                            bytes_read: consumed,
                        };
                    }
                    return BoundedAttempt {
                        outcome: Err(fault.into_core()),
                        bytes_read: consumed,
                    };
                }
                Ok(response) => {
                    consumed = consumed.saturating_add(response.bytes_read).min(total_limit);
                    let remaining_after = total_limit.saturating_sub(consumed);
                    if is_retryable_status(response.status) {
                        let hint = response.retry_after;
                        if attempt + 1 < max_attempts
                            && hint.is_none_or(|delay| delay <= MAX_RETRY_DELAY)
                        {
                            if remaining_after == 0 && consumed > 0 {
                                return BoundedAttempt {
                                    outcome: Ok(BoundedObject::Deferred { bytes_read: consumed }),
                                    bytes_read: consumed,
                                };
                            }
                            let delay = hint.unwrap_or_else(|| backoff(attempt));
                            if !delay.is_zero() {
                                thread::sleep(delay);
                            }
                            attempt += 1;
                            continue;
                        }
                        if let Some(delay) = hint {
                            return BoundedAttempt {
                                outcome: Err(classify_response(&response)
                                    .into_core()
                                    .with_cloud_sync_retry_after(delay)),
                                bytes_read: consumed,
                            };
                        }
                    }
                    if response.status == 401 {
                        return BoundedAttempt {
                            outcome: Err(Fault::Auth.into_core()),
                            bytes_read: consumed,
                        };
                    }
                    if response.status == 404 {
                        if !response.body_complete
                            && spec.error_body_limit < ERROR_BODY_MAX_BYTES
                        {
                            return BoundedAttempt {
                                outcome: Ok(BoundedObject::Deferred { bytes_read: consumed }),
                                bytes_read: consumed,
                            };
                        }
                        match error_code(&response).as_deref() {
                            Some("NoSuchBucket") => {
                                return BoundedAttempt {
                                    outcome: Err(Fault::BucketNotFound.into_core()),
                                    bytes_read: consumed,
                                };
                            }
                            Some("NoSuchKey") | None => {
                                return BoundedAttempt {
                                    outcome: Ok(BoundedObject::Missing),
                                    bytes_read: consumed,
                                };
                            }
                            Some(_) => {
                                return BoundedAttempt {
                                    outcome: Err(classify_response(&response).into_core()),
                                    bytes_read: consumed,
                                };
                            }
                        }
                    }
                    if !is_complete_read_status(response.status) {
                        if is_2xx(response.status) {
                            return BoundedAttempt {
                                outcome: Err(Fault::Protocol(format!(
                                    "完整读取只接受 HTTP 200，收到 HTTP {}，拒绝不完整内容",
                                    response.status
                                ))
                                .into_core()),
                                bytes_read: consumed,
                            };
                        }
                        if !response.body_complete
                            && spec.error_body_limit < ERROR_BODY_MAX_BYTES
                        {
                            return BoundedAttempt {
                                outcome: Ok(BoundedObject::Deferred { bytes_read: consumed }),
                                bytes_read: consumed,
                            };
                        }
                        return BoundedAttempt {
                            outcome: Err(classify_response(&response).into_core()),
                            bytes_read: consumed,
                        };
                    }
                    if response.body_overflow {
                        if prior > 0 {
                            return BoundedAttempt {
                                outcome: Ok(BoundedObject::Deferred { bytes_read: consumed }),
                                bytes_read: consumed,
                            };
                        }
                        return BoundedAttempt {
                            outcome: Ok(BoundedObject::TooLarge {
                                bytes_read: response.bytes_read,
                            }),
                            bytes_read: consumed,
                        };
                    }
                    if response.limit_reached && prior > 0 {
                        return BoundedAttempt {
                            outcome: Ok(BoundedObject::Deferred { bytes_read: consumed }),
                            bytes_read: consumed,
                        };
                    }
                    return BoundedAttempt {
                        outcome: Ok(BoundedObject::Found(response.body)),
                        bytes_read: consumed,
                    };
                }
            }
        }
    }

    fn get_object(&self, key: &str) -> Result<Option<(Vec<u8>, Option<String>)>> {
        validate_key(key)?;
        let response = self.execute(&RequestSpec {
            method: "GET",
            path: self.endpoint.object_path(key),
            query: &[],
            body: &[],
            headers: &[],
            max_body: if self.probe_cancel.is_some() { PROBE_OBJECT_BYTES as u64 } else { MAX_OBJECT_BYTES },
            error_body_limit: ERROR_BODY_MAX_BYTES,
            retry_transport: true,
        })?;
        if response.status == 404 {
            match error_code(&response).as_deref() {
                Some("NoSuchBucket") => return Err(Fault::BucketNotFound.into_core()),
                Some("NoSuchKey") | None => return Ok(None),
                Some(_) => return Err(classify_response(&response).into_core()),
            }
        }
        if !is_complete_read_status(response.status) {
            if is_2xx(response.status) {
                return Err(Fault::Protocol(format!(
                    "完整读取只接受 HTTP 200，收到 HTTP {}，拒绝不完整内容",
                    response.status
                ))
                .into_core());
            }
            return Err(classify_response(&response).into_core());
        }
        Ok(Some((response.body, response.etag)))
    }

    /// 成功响应的 ETag 缺失或不是可信强 ETag 时，对同一次 GET 响应做有界回读，
    /// 同时核对内容字节与版本；内容已变化（含被删除）即视为冲突，不把其他写端的
    /// ETag 当成自己的成功回执。
    fn verify_conditional_write_receipt(
        &self,
        key: &str,
        sent_bytes: &[u8],
    ) -> Result<ConditionalPut> {
        let Some((current_bytes, etag)) = self.get_object(key)? else {
            return Ok(ConditionalPut::Conflict);
        };
        if current_bytes != sent_bytes {
            return Ok(ConditionalPut::Conflict);
        }
        let Some(version) = etag.as_deref().and_then(parse_strong_etag) else {
            return Err(CoreError::Unsupported(format!(
                "S3 条件写入后的回读缺少可信强 ETag，无法确认写入回执：{key}"
            )));
        };
        Ok(ConditionalPut::Written { version })
    }

    fn query_prefix(&self, relative_prefix: &str) -> String {
        if self.endpoint.prefix.is_empty() {
            relative_prefix.to_string()
        } else {
            format!("{}/{}", self.endpoint.prefix, relative_prefix)
        }
    }

    fn list_objects_page(
        &self,
        relative_prefix: &str,
        token: Option<&str>,
        max_keys: Option<u32>,
    ) -> Result<xml::ListPage> {
        self.list_objects_page_with_delimiter(relative_prefix, token, max_keys, None)
    }

    fn list_objects_page_with_delimiter(
        &self,
        relative_prefix: &str,
        token: Option<&str>,
        max_keys: Option<u32>,
        delimiter: Option<&str>,
    ) -> Result<xml::ListPage> {
        let full_prefix = self.query_prefix(relative_prefix);
        let max_str = max_keys.map(|value| value.to_string());
        let mut params: Vec<(&str, &str)> =
            vec![("list-type", "2"), ("prefix", full_prefix.as_str())];
        if let Some(delimiter) = delimiter {
            params.push(("delimiter", delimiter));
        }
        if let Some(token) = token {
            params.push(("continuation-token", token));
        }
        if let Some(max) = max_str.as_deref() {
            params.push(("max-keys", max));
        }
        let response = self.execute(&RequestSpec {
            method: "GET",
            path: self.endpoint.bucket_path(),
            query: &params,
            body: &[],
            headers: &[],
            max_body: MAX_XML_BYTES,
            error_body_limit: ERROR_BODY_MAX_BYTES,
            retry_transport: true,
        })?;
        if response.status == 404 {
            let code = error_code(&response);
            if code.is_none() || code.as_deref() == Some("NoSuchBucket") {
                return Err(Fault::BucketNotFound.into_core());
            }
        }
        if !is_complete_read_status(response.status) {
            if is_2xx(response.status) {
                return Err(Fault::Protocol(format!(
                    "列举只接受 HTTP 200，收到 HTTP {}，拒绝不完整响应",
                    response.status
                ))
                .into_core());
            }
            return Err(classify_response(&response).into_core());
        }
        xml::parse_list_page(&response.body)
    }

    fn list_prefix(&self, prefix: &str) -> Result<Vec<String>> {
        validate_list_prefix(prefix)?;
        let base = if self.endpoint.prefix.is_empty() {
            String::new()
        } else {
            format!("{}/", self.endpoint.prefix)
        };
        let base_marker = if self.endpoint.prefix.is_empty() {
            ""
        } else {
            self.endpoint.prefix.as_str()
        };
        let mut keys = Vec::new();
        let mut token: Option<String> = None;
        let mut previous_token: Option<String> = None;
        let mut pages = 0usize;
        loop {
            let page = self.list_objects_page(prefix, token.as_deref(), None)?;
            for raw_key in page.keys {
                if (!base_marker.is_empty() && raw_key == base_marker) || raw_key.ends_with('/') {
                    continue;
                }
                let Some(relative) = raw_key.strip_prefix(&base) else {
                    return Err(CoreError::Corrupt(
                        "S3 列举返回了配置前缀之外的对象".to_string(),
                    ));
                };
                if relative.is_empty() {
                    continue;
                }
                if !relative.starts_with(prefix) {
                    return Err(CoreError::Corrupt(
                        "S3 列举返回了请求前缀之外的对象".to_string(),
                    ));
                }
                validate_key(relative)?;
                keys.push(relative.to_string());
            }
            if !page.is_truncated {
                break;
            }
            let Some(next) = page.next_token.filter(|value| !value.is_empty()) else {
                return Err(CoreError::Corrupt("S3 列举响应缺少续页令牌".to_string()));
            };
            if previous_token.as_deref() == Some(next.as_str()) {
                return Err(CoreError::Corrupt("S3 列举续页令牌重复".to_string()));
            }
            if pages >= MAX_LIST_PAGES {
                return Err(CoreError::Corrupt("S3 列举页数超过上限".to_string()));
            }
            previous_token = Some(next.clone());
            token = Some(next);
            pages += 1;
        }
        keys.sort();
        keys.dedup();
        Ok(keys)
    }

    fn conditional_unsupported(response: &RawResponse, code: Option<&str>) -> bool {
        if response.status == 501 {
            return true;
        }
        if code == Some("NotImplemented") {
            return true;
        }
        response.status == 400
            && matches!(
                code,
                Some("InvalidArgument" | "InvalidRequest" | "NotImplemented" | "Unsupported")
            )
    }
}

impl SyncStorage for S3Storage {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.get_object(key)?.map(|(bytes, _)| bytes))
    }

    fn get_bounded(&self, key: &str, max_bytes: u64) -> Result<BoundedObject> {
        self.get_object_bounded(key, max_bytes)
    }

    fn get_bounded_accounted(&self, key: &str, max_bytes: u64) -> Result<BoundedRead> {
        self.get_object_bounded_accounted(key, max_bytes)
    }

    fn get_bounded_with_usage(&self, key: &str, max_bytes: u64) -> BoundedAttempt {
        self.get_object_bounded_with_usage(key, max_bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        validate_key(key)?;
        if bytes.len() as u64 > MAX_OBJECT_BYTES {
            return Err(CoreError::Unsupported(
                "S3 对象超过 256 MiB 上限".to_string(),
            ));
        }
        let headers = [("content-type", CONTENT_TYPE_OCTET)];
        let response = self.execute(&RequestSpec {
            method: "PUT",
            path: self.endpoint.object_path(key),
            query: &[],
            body: bytes,
            headers: &headers,
            max_body: MAX_XML_BYTES,
            error_body_limit: ERROR_BODY_MAX_BYTES,
            retry_transport: true,
        })?;
        if is_complete_write_status(response.status) {
            return Ok(());
        }
        if is_2xx(response.status) {
            return Err(CoreError::Corrupt(format!(
                "S3 写入未确认完成（HTTP {}），不视为写入成功",
                response.status
            )));
        }
        Err(classify_response(&response).into_core())
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        self.list_prefix(prefix)
    }

    fn get_with_version(&self, key: &str) -> Result<Option<VersionedBytes>> {
        let Some((bytes, etag)) = self.get_object(key)? else {
            return Ok(None);
        };
        let Some(version) = etag.as_deref().and_then(parse_strong_etag) else {
            return Err(CoreError::Unsupported(format!(
                "S3 对象缺少可信强 ETag（弱/非法验证器不可用于条件发布）：{key}"
            )));
        };
        Ok(Some(VersionedBytes { bytes, version }))
    }

    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> Result<ConditionalPut> {
        validate_key(key)?;
        if bytes.len() as u64 > MAX_OBJECT_BYTES {
            return Err(CoreError::Unsupported(
                "S3 对象超过 256 MiB 上限".to_string(),
            ));
        }
        let condition = match expected_version {
            None => ("If-None-Match", "*".to_string()),
            Some(raw) => {
                let strong = parse_strong_etag(raw).ok_or_else(|| {
                    CoreError::Corrupt(
                        "条件写入版本戳非法：仅接受规范强 ETag（弱/通配/非引号输入拒绝）"
                            .to_string(),
                    )
                })?;
                ("If-Match", strong)
            }
        };
        let headers = [
            ("content-type", CONTENT_TYPE_OCTET),
            (condition.0, condition.1.as_str()),
        ];
        let response = self.execute(&RequestSpec {
            method: "PUT",
            path: self.endpoint.object_path(key),
            query: &[],
            body: bytes,
            headers: &headers,
            max_body: MAX_XML_BYTES,
            error_body_limit: ERROR_BODY_MAX_BYTES,
            retry_transport: false,
        })?;
        let code = error_code(&response);
        if is_complete_write_status(response.status) {
            if let Some(version) = response.etag.as_deref().and_then(parse_strong_etag) {
                return Ok(ConditionalPut::Written { version });
            }
            return self.verify_conditional_write_receipt(key, bytes);
        }
        if is_2xx(response.status) {
            return Err(CoreError::Corrupt(format!(
                "S3 条件写入未确认完成（HTTP {}），不视为成功",
                response.status
            )));
        }
        if response.status == 412
            || (response.status == 409
                && matches!(
                    code.as_deref(),
                    None | Some("ConditionalRequestConflict") | Some("PreconditionFailed")
                ))
        {
            return Ok(ConditionalPut::Conflict);
        }
        if Self::conditional_unsupported(&response, code.as_deref()) {
            return Err(CoreError::Unsupported(
                "S3 服务端不支持原子条件写入（If-Match / If-None-Match），已拒绝覆盖".to_string(),
            ));
        }
        Err(classify_response(&response).into_core())
    }
}
