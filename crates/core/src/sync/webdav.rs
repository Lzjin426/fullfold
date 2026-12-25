//! WebDAV 存储后端（坚果云 / Nextcloud / 群晖等）。
//!
//! 远端布局沿用 M1a 协议：`<directory>/head.json` 与
//! `<directory>/o|t|m|c|i/<sha>`。认证使用 Basic（应用密码），凭证只存在内存中；
//! 默认禁用自动重定向并仅手动跟随同源跳转，绝不把 `Authorization` 发往其它主机。
//!
//! 非回环地址的所有请求经 [`crate::net::agent_with_redirects`] 继承进程代理与
//! 超时；回环地址（`127.0.0.1` / `localhost` / `::1`）改用
//! [`crate::net::direct_agent_with_timeouts`] 强制直连，避免系统代理劫持本地
//! 服务与测试 stub。所有请求由内置限频器串行化，保证相邻请求间隔不少于 `min_request_interval_ms`（默认 350ms，
//! 适配坚果云等限频服务）。本版按对象粒度幂等 PUT：不做目录列举缓存或多文件
//! 合并，大文件分块续传由「对象级幂等 PUT + 引擎按 `object_exists` 跳过已完成
//! 分块」自然满足。

use std::fmt;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use url::{Host, Position, Url};

use crate::sync::catalog::{canonical_manifest_json, parse_catalog_manifest, CATALOG_MANIFEST_PATH};
use crate::sync::protocol::{
    sha256_hex, verify_object_for_key, Head, ObjectKey, CHUNK_SIZE_BYTES, CHUNK_THRESHOLD_BYTES,
    HEAD_FILE_NAME,
};
use crate::sync::remote::{
    CatalogManifestRemote, CatalogPutOutcome, HeadRef, RemoteError, RemoteErrorKind, SyncRemote,
};

/// 远端响应体读取上限（64 MiB），同时作为 JSON 对象的协议大小上限。
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;
/// 默认同步目录。
const DEFAULT_DIRECTORY: &str = "/Fullfold";
/// 默认相邻请求最小间隔（毫秒）。
const DEFAULT_MIN_INTERVAL_MS: u64 = 350;
/// 手动跟随同源重定向的最大次数。
const MAX_REDIRECTS: usize = 3;
/// 协议对象子集合；首次写入前逐级建立。
const SUBCOLLECTIONS: [&str; 5] = ["o", "c", "i", "t", "m"];
/// 写探测文件名前缀。
const PROBE_PREFIX: &str = ".fullfold-probe-";
/// 对象存在性探测（HEAD 不可用时）的极简 PROPFIND 请求体。
const PROPFIND_BODY: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:getetag/></d:prop></d:propfind>"#;

/// WebDAV 同步配置；`Debug` 输出对用户名与应用密码脱敏。
#[derive(Clone, PartialEq, Eq)]
pub struct WebDavConfig {
    /// 服务工作区根地址（如 `https://dav.jianguoyun.com/dav/` 或
    /// `https://cloud.example/remote.php/dav/files/alice`）；必须为 http(s)，
    /// 不允许内嵌用户名/密码。
    pub url: String,
    /// WebDAV 用户名（或邮箱）。
    pub username: String,
    /// 应用密码（`Debug` 始终脱敏，绝不落盘或进入错误消息）。
    pub password: String,
    /// 同步目录（默认 `/Fullfold`；构造后端时归一化为前导 `/`、无尾 `/`）。
    pub directory: String,
    /// 相邻请求最小间隔（毫秒，默认 350；测试可设为 0）。
    pub min_request_interval_ms: u64,
}

impl Default for WebDavConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            username: String::new(),
            password: String::new(),
            directory: DEFAULT_DIRECTORY.to_string(),
            min_request_interval_ms: DEFAULT_MIN_INTERVAL_MS,
        }
    }
}

impl WebDavConfig {
    /// 以服务地址、用户名与应用密码构造（目录默认 `/Fullfold`，间隔 350ms）。
    pub fn new(
        url: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            url: url.into(),
            username: username.into(),
            password: password.into(),
            ..Self::default()
        }
    }

    /// 设置同步目录。
    pub fn with_directory(mut self, directory: impl Into<String>) -> Self {
        self.directory = directory.into();
        self
    }

    /// 设置相邻请求最小间隔（毫秒）。
    pub fn with_min_request_interval_ms(mut self, milliseconds: u64) -> Self {
        self.min_request_interval_ms = milliseconds;
        self
    }
}

impl fmt::Debug for WebDavConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebDavConfig")
            .field("url", &redact_url_userinfo(&self.url))
            .field("username", &"<redacted>")
            .field("password", &"<redacted>")
            .field("directory", &self.directory)
            .field("min_request_interval_ms", &self.min_request_interval_ms)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Read,
    Write,
}

struct LimiterState {
    last_start: Option<Instant>,
}

struct RawResponse {
    status: u16,
    etag: Option<String>,
    retry_after: Option<Duration>,
    location: Option<String>,
    body: Vec<u8>,
}

enum ReadbackOutcome {
    Matches(HeadRef),
    Mismatch,
}

/// WebDAV 远端；`Debug` 输出脱敏，不包含凭证或 `Authorization`。
pub struct WebDavRemote {
    config: WebDavConfig,
    origin: String,
    /// 已编码的 base URL 路径前缀（无尾 `/`，可为空）。
    base_path: String,
    dir_segments: Vec<String>,
    /// `<origin><base_path>/<encoded directory>`。
    dir_url: String,
    head_url: String,
    /// 完整 `Basic <base64(username:password)>` 头值，绝不进入日志或 `Debug`。
    auth_header: String,
    agent: ureq::Agent,
    limiter: Mutex<LimiterState>,
    ensured: AtomicBool,
    ensure_lock: Mutex<()>,
}

impl fmt::Debug for WebDavRemote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebDavRemote")
            .field("config", &self.config)
            .field("origin", &self.origin)
            .field("base_path", &self.base_path)
            .finish()
    }
}

fn config_error(message: impl Into<String>) -> RemoteError {
    RemoteError::new(RemoteErrorKind::Config(message.into()))
}

fn normalize_directory(raw: &str) -> Result<String, RemoteError> {
    let trimmed = raw.trim();
    let effective = if trimmed.is_empty() {
        DEFAULT_DIRECTORY
    } else {
        trimmed
    };
    let without_edges = effective.trim_matches('/');
    if without_edges.is_empty() {
        return Err(config_error("同步目录不能为空。"));
    }
    let mut segments = Vec::new();
    for segment in without_edges.split('/') {
        if segment.is_empty() {
            return Err(config_error("同步目录不能包含空路径段。"));
        }
        if segment == "." || segment == ".." {
            return Err(config_error("同步目录不能包含 . 或 .. 路径段。"));
        }
        if segment.contains('\\') || segment.contains('\0') || segment.chars().any(char::is_control)
        {
            return Err(config_error("同步目录包含非法字符。"));
        }
        segments.push(segment);
    }
    if crate::util::has_windows_drive_prefix(segments[0]) {
        return Err(config_error("同步目录不能是盘符绝对路径。"));
    }
    Ok(format!("/{}", segments.join("/")))
}

/// 判定配置 URL 的主机是否为回环（`127.0.0.1` / `::1` / `localhost`，忽略大小写）。
/// 非法 URL 返回 `false`，由后续校验给出配置错误。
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

/// 校验并解析 base URL，返回 `(origin, base_path)`。
fn parse_base_url(raw: &str) -> Result<(Url, String, String), RemoteError> {
    if raw.is_empty() {
        return Err(config_error("WebDAV 地址不能为空。"));
    }
    let url = Url::parse(raw)
        .map_err(|_| config_error("WebDAV 地址不是合法 URL，请填写 http(s):// 地址。"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(config_error("WebDAV 地址必须以 http:// 或 https:// 开头。"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(config_error(
            "WebDAV 地址不能包含用户名或密码，请填写到账号和应用密码字段。",
        ));
    }
    if url.host_str().map(str::is_empty).unwrap_or(true) {
        return Err(config_error("WebDAV 地址缺少主机名。"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(config_error("WebDAV 地址不能带查询参数或锚点。"));
    }
    let origin = url[..Position::BeforePath].to_string();
    let raw_path = url.path().trim_end_matches('/');
    let base_path = if raw_path.is_empty() {
        String::new()
    } else {
        raw_path.to_string()
    };
    Ok((url, origin, base_path))
}

/// 手写 Base64（仅编码），避免为本后端新增依赖。
fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let bits = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((bits >> 18) & 63) as usize] as char);
        out.push(TABLE[((bits >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((bits >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(bits & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// ETag → 归一化 token（去弱前缀 `W/` 与外层引号）；空值返回 `None`。
fn normalize_etag(raw: &str) -> Option<String> {
    let mut token = raw.trim();
    if token.get(..2).is_some_and(|prefix| prefix.eq_ignore_ascii_case("w/")) {
        token = token.get(2..).unwrap_or("").trim();
    }
    if token.len() >= 2 && token.starts_with('"') && token.ends_with('"') {
        token = &token[1..token.len() - 1];
    }
    let token = token.trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

/// 归一化 token → RFC 7232 `If-Match` 实体标签（需要带引号）。
fn if_match_header(token: &str) -> String {
    let token = token.trim();
    if token == "*" || (token.len() >= 2 && token.starts_with('"') && token.ends_with('"')) {
        token.to_string()
    } else {
        format!("\"{token}\"")
    }
}

/// 条件写 `If-Match` 候选值：优先 RFC 7232 带引号的强实体标签；当归一化 token
/// 本身是裸形态（例如坚果云 `GET` 返回的无引号 22 字符 ETag，其 `If-Match`
/// 只接受原样裸值、带引号会返回 412）时，追加裸形态作为 412 且远端头部未变时
/// 的回退候选。弱 ETag 的 `W/` 已在 `normalize_etag` 阶段剥离，弱 ETag 仍先按
/// 强标签带引号发送，维持既有语义。
fn if_match_candidates(token: &str) -> Vec<String> {
    let token = token.trim();
    if token.is_empty() {
        return Vec::new();
    }
    if token == "*" {
        return vec!["*".to_string()];
    }
    let quoted = if_match_header(token);
    let mut candidates = vec![quoted.clone()];
    let already_quoted = token.len() >= 2 && token.starts_with('"') && token.ends_with('"');
    if !already_quoted && token != quoted {
        candidates.push(token.to_string());
    }
    candidates
}

fn parse_http_date(value: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc2822(value) {
        return Some(parsed.with_timezone(&chrono::Utc));
    }
    for format in ["%a, %d %b %Y %H:%M:%S GMT", "%A, %d-%b-%y %H:%M:%S GMT"] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(value, format) {
            return Some(chrono::DateTime::from_naive_utc_and_offset(
                naive,
                chrono::Utc,
            ));
        }
    }
    None
}

fn parse_retry_after(value: &str) -> Option<Duration> {
    parse_retry_after_at(value, chrono::Utc::now())
}

fn parse_retry_after_at(value: &str, now: chrono::DateTime<chrono::Utc>) -> Option<Duration> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(seconds) = trimmed.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let target = parse_http_date(trimmed)?;
    let millis = (target - now).num_milliseconds().max(0);
    Some(Duration::from_millis(millis as u64))
}

fn encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn encode_path(path: &str) -> String {
    path.split('/').map(encode_segment).collect::<Vec<_>>().join("/")
}

fn is_success(status: u16) -> bool {
    (200..300).contains(&status)
}

fn classify_status(status: u16, retry_after: Option<Duration>, phase: Phase) -> RemoteErrorKind {
    match status {
        401 => RemoteErrorKind::Auth,
        403 => match phase {
            Phase::Read => RemoteErrorKind::Auth,
            Phase::Write => RemoteErrorKind::Permission,
        },
        404 | 410 => RemoteErrorKind::BucketNotFound,
        408 => RemoteErrorKind::Network,
        409 | 412 => RemoteErrorKind::Conflict { current: None },
        429 => RemoteErrorKind::RateLimited { retry_after },
        503 if retry_after.is_some() => RemoteErrorKind::RateLimited { retry_after },
        507 => RemoteErrorKind::QuotaExceeded,
        500..=599 => RemoteErrorKind::Server { status },
        _ => RemoteErrorKind::Protocol(format!("HTTP {status}")),
    }
}

fn classified_error(response: &RawResponse, phase: Phase) -> RemoteError {
    RemoteError::new(classify_status(
        response.status,
        response.retry_after,
        phase,
    ))
}

fn head_matches_expected(current: Option<&HeadRef>, expected: Option<&HeadRef>) -> bool {
    match (current, expected) {
        (None, None) => true,
        (Some(current), Some(expected)) => current.head == expected.head,
        _ => false,
    }
}

impl WebDavRemote {
    /// 按配置构造后端：非回环地址使用 [`crate::net::agent_with_redirects`]
    /// （禁自动重定向，继承进程代理与超时）；回环地址（`127.0.0.1`、`::1`、
    /// `localhost`，忽略大小写）使用 [`crate::net::direct_agent_with_timeouts`]
    /// 强制直连，避免系统代理劫持本地服务或测试 stub。重定向仍由本后端仅手动
    /// 跟随同源跳转。
    pub fn new(config: WebDavConfig) -> Result<Self, RemoteError> {
        let agent = if is_loopback_url(&config.url) {
            crate::net::direct_agent_with_timeouts(
                crate::net::CONNECT_TIMEOUT,
                crate::net::READ_TIMEOUT,
                0,
            )
        } else {
            crate::net::agent_with_redirects(0)
        };
        Self::with_agent(config, agent)
    }

    /// 使用调用方提供的 `ureq::Agent` 构造（测试回环直连或自定义超时用；调用方
    /// 应传入 `redirects = 0` 的 Agent，跨主机跳转仍由本后端拒绝）。
    pub fn with_agent(config: WebDavConfig, agent: ureq::Agent) -> Result<Self, RemoteError> {
        let mut normalized = config;
        normalized.url = normalized.url.trim().to_string();
        normalized.username = normalized.username.trim().to_string();
        normalized.directory = normalize_directory(&normalized.directory)?;
        if normalized.username.is_empty() {
            return Err(config_error("WebDAV 用户名不能为空。"));
        }
        if normalized.password.is_empty() {
            return Err(config_error("WebDAV 应用密码不能为空。"));
        }
        let (_url, origin, base_path) = parse_base_url(&normalized.url)?;
        let dir_segments: Vec<String> = normalized
            .directory
            .trim_matches('/')
            .split('/')
            .map(str::to_string)
            .collect();
        let encoded_dir = dir_segments
            .iter()
            .map(|segment| encode_segment(segment))
            .collect::<Vec<_>>()
            .join("/");
        let dir_url = format!("{origin}{base_path}/{encoded_dir}");
        let head_url = format!("{dir_url}/{HEAD_FILE_NAME}");
        let credentials = format!("{}:{}", normalized.username, normalized.password);
        let auth_header = format!("Basic {}", base64_encode(credentials.as_bytes()));
        Ok(Self {
            config: normalized,
            origin,
            base_path,
            dir_segments,
            dir_url,
            head_url,
            auth_header,
            agent,
            limiter: Mutex::new(LimiterState { last_start: None }),
            ensured: AtomicBool::new(false),
            ensure_lock: Mutex::new(()),
        })
    }

    /// 归一化后的当前配置（只读）。
    pub fn config(&self) -> &WebDavConfig {
        &self.config
    }

    /// 对象的完整远端 URL（各路径段独立 UTF-8 百分号编码，不双重编码 `/`）。
    pub fn object_url(&self, key: &ObjectKey) -> Result<String, RemoteError> {
        key.validate()
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        Ok(format!(
            "{}/{}",
            self.dir_url,
            encode_path(&key.relative_path())
        ))
    }

    fn base_prefix(&self) -> String {
        format!("{}{}", self.origin, self.base_path)
    }

    fn dir_level_url(&self, end_index: usize) -> String {
        let encoded = self.dir_segments[..=end_index]
            .iter()
            .map(|segment| encode_segment(segment))
            .collect::<Vec<_>>()
            .join("/");
        format!("{}/{}", self.base_prefix(), encoded)
    }

    /// 发送一次 HTTP 请求并跟随同源重定向；绝不给其它主机带 `Authorization`。
    fn send(
        &self,
        method: &str,
        url: &str,
        body: &[u8],
        headers: &[(&str, &str)],
    ) -> Result<RawResponse, RemoteError> {
        let mut current =
            Url::parse(url).map_err(|_| RemoteError::protocol("WebDAV 请求地址非法"))?;
        for hop in 0..=MAX_REDIRECTS {
            let response = self.send_once(method, &current, body, headers)?;
            if matches!(response.status, 301 | 302 | 303 | 307 | 308) {
                let Some(location) = response.location.as_deref() else {
                    return Err(RemoteError::protocol(format!(
                        "WebDAV 重定向缺少 Location（HTTP {}）",
                        response.status
                    )));
                };
                if hop == MAX_REDIRECTS {
                    return Err(RemoteError::protocol("WebDAV 重定向次数过多"));
                }
                let next = current
                    .join(location)
                    .map_err(|_| RemoteError::protocol("WebDAV 重定向地址非法"))?;
                let next_origin = next[..Position::BeforePath].to_string();
                if next_origin != self.origin {
                    return Err(RemoteError::protocol(
                        "WebDAV 服务重定向到了其它主机，已拒绝以保护登录凭证",
                    ));
                }
                current = next;
                continue;
            }
            return Ok(response);
        }
        Err(RemoteError::protocol("WebDAV 重定向次数过多"))
    }

    fn send_once(
        &self,
        method: &str,
        url: &Url,
        body: &[u8],
        headers: &[(&str, &str)],
    ) -> Result<RawResponse, RemoteError> {
        // 持锁跨越整个请求：WebDavRemote 内部串行，相邻请求间隔不小于配置值。
        let mut limiter = self
            .limiter
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(last) = limiter.last_start {
            let interval = Duration::from_millis(self.config.min_request_interval_ms);
            if interval > Duration::ZERO {
                let elapsed = last.elapsed();
                if elapsed < interval {
                    std::thread::sleep(interval - elapsed);
                }
            }
        }
        limiter.last_start = Some(Instant::now());

        let mut request = self.agent.request(method, url.as_str());
        request = request.set("Authorization", &self.auth_header);
        for (name, value) in headers {
            request = request.set(name, value);
        }
        let result = if matches!(method, "PUT" | "POST" | "PROPFIND") {
            request.send_bytes(body)
        } else {
            request.call()
        };
        let response = match result {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(ureq::Error::Transport(_)) => {
                return Err(RemoteError::new(RemoteErrorKind::Network));
            }
        };
        let status = response.status();
        let etag = response.header("etag").and_then(normalize_etag);
        let retry_after = response.header("retry-after").and_then(parse_retry_after);
        let location = response.header("location").map(str::to_string);
        let mut response_body = Vec::new();
        if method != "HEAD" {
            let mut reader = response.into_reader().take(MAX_RESPONSE_BYTES + 1);
            reader.read_to_end(&mut response_body).map_err(|_| {
                RemoteError::new(RemoteErrorKind::Network)
            })?;
            if response_body.len() as u64 > MAX_RESPONSE_BYTES {
                return Err(RemoteError::protocol(format!(
                    "响应体超过 {MAX_RESPONSE_BYTES} 字节上限"
                )));
            }
        }
        Ok(RawResponse {
            status,
            etag,
            retry_after,
            location,
            body: response_body,
        })
    }

    fn mkcol(&self, url: &str) -> Result<(), RemoteError> {
        let response = self.send("MKCOL", url, &[], &[])?;
        // 405：集合已存在（或服务端不接受重复创建），按成功处理。
        if is_success(response.status) || response.status == 405 {
            return Ok(());
        }
        Err(classified_error(&response, Phase::Write))
    }

    fn ensure_dir_chain(&self) -> Result<(), RemoteError> {
        for index in 0..self.dir_segments.len() {
            let url = self.dir_level_url(index);
            self.mkcol(&url)?;
        }
        Ok(())
    }

    fn ensure_collections_force(&self) -> Result<(), RemoteError> {
        self.ensure_dir_chain()?;
        for name in SUBCOLLECTIONS {
            let url = format!("{}/{}", self.dir_url, name);
            self.mkcol(&url)?;
        }
        self.ensured.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn ensure_collections(&self) -> Result<(), RemoteError> {
        if self.ensured.load(Ordering::SeqCst) {
            return Ok(());
        }
        let _guard = self
            .ensure_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if self.ensured.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.ensure_collections_force()
    }

    fn fetch_head_raw(&self) -> Result<Option<(Vec<u8>, Option<String>)>, RemoteError> {
        let response = self.send("GET", &self.head_url, &[], &[])?;
        match response.status {
            404 | 410 => Ok(None),
            status if is_success(status) => Ok(Some((response.body, response.etag))),
            _ => Err(classified_error(&response, Phase::Read)),
        }
    }

    fn fetch_head(&self) -> Result<Option<HeadRef>, RemoteError> {
        match self.fetch_head_raw()? {
            None => Ok(None),
            Some((bytes, token)) => {
                let head = Head::parse(&bytes)
                    .map_err(|error| RemoteError::protocol(error.to_string()))?;
                Ok(Some(HeadRef { head, token }))
            }
        }
    }

    fn verify_head_readback(
        &self,
        new: &Head,
        expected_body: &[u8],
    ) -> Result<ReadbackOutcome, RemoteError> {
        match self.fetch_head_raw()? {
            None => Ok(ReadbackOutcome::Mismatch),
            Some((bytes, token)) => {
                if bytes == expected_body {
                    Ok(ReadbackOutcome::Matches(HeadRef {
                        head: new.clone(),
                        token,
                    }))
                } else {
                    Ok(ReadbackOutcome::Mismatch)
                }
            }
        }
    }

    /// 无条件 PUT + 立即回读校验，最多 2 次；仍不一致则返回 `Conflict` 供引擎重试。
    fn put_head_unconditional(
        &self,
        expected: Option<&HeadRef>,
        new: &Head,
        body: &[u8],
    ) -> Result<HeadRef, RemoteError> {
        let mut cached_current: Option<Option<HeadRef>> = None;
        let mut last_current: Option<HeadRef> = None;
        for _attempt in 0..2 {
            let current = match cached_current.take() {
                Some(current) => current,
                None => self.fetch_head()?,
            };
            if !head_matches_expected(current.as_ref(), expected) {
                return Err(RemoteError::new(RemoteErrorKind::Conflict { current }));
            }
            let response = self.send(
                "PUT",
                &self.head_url,
                body,
                &[("Content-Type", "application/json")],
            )?;
            if !is_success(response.status) {
                return Err(classified_error(&response, Phase::Write));
            }
            match self.verify_head_readback(new, body)? {
                ReadbackOutcome::Matches(readback) => {
                    let token = readback.token.or(response.etag);
                    return Ok(HeadRef {
                        head: new.clone(),
                        token,
                    });
                }
                ReadbackOutcome::Mismatch => {
                    // 读失败必须原样返回对应错误，绝不能当成 head 不存在而再次无条件覆盖。
                    let after = self.fetch_head()?;
                    last_current = after.clone();
                    cached_current = Some(after);
                }
            }
        }
        Err(RemoteError::new(RemoteErrorKind::Conflict {
            current: last_current,
        }))
    }

    fn propfind_exists(&self, url: &str) -> Result<bool, RemoteError> {
        let response = self.send(
            "PROPFIND",
            url,
            PROPFIND_BODY,
            &[
                ("Depth", "0"),
                ("Content-Type", "application/xml; charset=utf-8"),
            ],
        )?;
        match response.status {
            207 => Ok(true),
            404 | 410 => Ok(false),
            status if is_success(status) => Ok(true),
            _ => Err(classified_error(&response, Phase::Read)),
        }
    }
}

impl SyncRemote for WebDavRemote {
    fn test_connection(&self) -> Result<(), RemoteError> {
        self.ensure_collections()?;
        let nonce = crate::util::new_ulid();
        let probe_name = format!("{PROBE_PREFIX}{nonce}");
        let probe_url = format!("{}/{}", self.dir_url, encode_segment(&probe_name));
        let body = nonce.as_bytes();
        let put = self.send(
            "PUT",
            &probe_url,
            body,
            &[("Content-Type", "application/octet-stream")],
        )?;
        if !is_success(put.status) {
            return Err(classified_error(&put, Phase::Write));
        }
        let get = self.send("GET", &probe_url, &[], &[])?;
        if !is_success(get.status) {
            return Err(classified_error(&get, Phase::Read));
        }
        if get.body != body {
            return Err(RemoteError::protocol(
                "写探测回读内容不一致，WebDAV 服务可能改写了上传内容",
            ));
        }
        // 清理探测对象：DELETE 被拒不影响「可写」结论（探测体仅 26 字节，不残留大文件）。
        let _ = self.send("DELETE", &probe_url, &[], &[]);
        Ok(())
    }

    fn test_connection_readonly(&self) -> Result<(), RemoteError> {
        // 只读探测：PROPFIND(Depth: 0) 探测目录 + GET head.json；绝不 MKCOL/PUT/DELETE。
        let dir = self.send(
            "PROPFIND",
            &self.dir_url,
            PROPFIND_BODY,
            &[
                ("Depth", "0"),
                ("Content-Type", "application/xml; charset=utf-8"),
            ],
        )?;
        match dir.status {
            207 => {}
            // 目录尚未建立：只读探测不创建目录，继续核对 head.json。
            404 | 410 => {}
            status if is_success(status) => {}
            _ => return Err(classified_error(&dir, Phase::Read)),
        }
        // head.json 404/410 视为空库成功；401/403 返回 Auth 错误；合法头部需可解析。
        let _ = self.fetch_head()?;
        Ok(())
    }

    fn get_head(&self) -> Result<Option<HeadRef>, RemoteError> {
        self.fetch_head()
    }

    fn put_head(&self, expected: Option<&HeadRef>, new: &Head) -> Result<HeadRef, RemoteError> {
        new.validate()
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let body = new.to_json_bytes();
        self.ensure_collections()?;

        let conditional: Option<(&'static str, Vec<String>)> = match expected {
            None => Some(("If-None-Match", vec!["*".to_string()])),
            Some(current) => current
                .token
                .as_deref()
                .map(|token| ("If-Match", if_match_candidates(token))),
        };

        if let Some((header_name, candidates)) = conditional {
            let mut final_response = None;
            for (index, header_value) in candidates.iter().enumerate() {
                let headers = [
                    ("Content-Type", "application/json"),
                    (header_name, header_value.as_str()),
                ];
                let mut response = self.send("PUT", &self.head_url, &body, &headers)?;
                if response.status == 409 {
                    // 409 可能是条件写冲突，也可能是父集合缺失。
                    let current = self.fetch_head().ok().flatten();
                    if !head_matches_expected(current.as_ref(), expected) {
                        return Err(RemoteError::new(RemoteErrorKind::Conflict {
                            current,
                        }));
                    }
                    self.ensure_dir_chain()?;
                    response = self.send("PUT", &self.head_url, &body, &headers)?;
                }
                if response.status == 412 && index + 1 < candidates.len() {
                    // 412 且远端头部与预期一致：先排除并发更新，再回退下一个候选
                    // （裸 ETag 形态）；若远端已变则直接按冲突返回。
                    let current = self.fetch_head().ok().flatten();
                    if !head_matches_expected(current.as_ref(), expected) {
                        return Err(RemoteError::new(RemoteErrorKind::Conflict {
                            current,
                        }));
                    }
                    continue;
                }
                if response.status == 412 || response.status == 409 {
                    let current = self.fetch_head().ok().flatten();
                    return Err(RemoteError::new(RemoteErrorKind::Conflict {
                        current,
                    }));
                }
                final_response = Some(response);
                break;
            }
            let response = final_response.ok_or_else(|| {
                RemoteError::protocol("条件写候选为空，无法发送头部写入请求")
            })?;
            if is_success(response.status) {
                match self.verify_head_readback(new, &body)? {
                    ReadbackOutcome::Matches(readback) => {
                        let token = readback.token.or(response.etag);
                        return Ok(HeadRef {
                            head: new.clone(),
                            token,
                        });
                    }
                    ReadbackOutcome::Mismatch => {
                        return self.put_head_unconditional(expected, new, &body);
                    }
                }
            }
            if !matches!(response.status, 400 | 501) {
                return Err(classified_error(&response, Phase::Write));
            }
        }
        self.put_head_unconditional(expected, new, &body)
    }

    fn object_exists(&self, key: &ObjectKey) -> Result<bool, RemoteError> {
        let url = self.object_url(key)?;
        let response = self.send("HEAD", &url, &[], &[])?;
        match response.status {
            404 | 410 => Ok(false),
            405 | 501 => self.propfind_exists(&url),
            status if is_success(status) => Ok(true),
            _ => Err(classified_error(&response, Phase::Read)),
        }
    }

    fn get_object(&self, key: &ObjectKey) -> Result<Option<Vec<u8>>, RemoteError> {
        let url = self.object_url(key)?;
        let response = self.send("GET", &url, &[], &[])?;
        match response.status {
            404 | 410 => Ok(None),
            status if is_success(status) => {
                verify_object_for_key(key, &response.body)
                    .map_err(|error| RemoteError::protocol(error.to_string()))?;
                Ok(Some(response.body))
            }
            _ => Err(classified_error(&response, Phase::Read)),
        }
    }

    fn put_object(&self, key: &ObjectKey, bytes: &[u8]) -> Result<(), RemoteError> {
        key.validate()
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let size = bytes.len() as u64;
        match key {
            ObjectKey::Blob(_) if size > CHUNK_THRESHOLD_BYTES => {
                return Err(RemoteError::protocol(format!(
                    "Blob 超过 {CHUNK_THRESHOLD_BYTES} 字节上限，应改用分块"
                )));
            }
            ObjectKey::Chunk(_) if size == 0 || size > CHUNK_SIZE_BYTES => {
                return Err(RemoteError::protocol(format!(
                    "Chunk 大小非法：{size} 字节"
                )));
            }
            ObjectKey::FileIndex(_) | ObjectKey::Tree(_) | ObjectKey::Commit(_)
                if size > MAX_RESPONSE_BYTES =>
            {
                return Err(RemoteError::protocol(format!(
                    "JSON 对象超过 {MAX_RESPONSE_BYTES} 字节上限"
                )));
            }
            _ => {}
        }
        verify_object_for_key(key, bytes)
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        self.ensure_collections()?;
        let url = self.object_url(key)?;
        let headers = [("Content-Type", "application/octet-stream")];
        let mut response = self.send("PUT", &url, bytes, &headers)?;
        if response.status == 409 || response.status == 404 {
            let prefix = key.relative_path();
            let prefix = prefix.split('/').next().unwrap_or_default();
            self.ensure_dir_chain()?;
            self.mkcol(&format!("{}/{}", self.dir_url, prefix))?;
            response = self.send("PUT", &url, bytes, &headers)?;
        }
        if is_success(response.status) {
            return Ok(());
        }
        Err(classified_error(&response, Phase::Write))
    }

    fn delete_object(&self, key: &ObjectKey) -> Result<(), RemoteError> {
        let url = self.object_url(key)?;
        let response = self.send("DELETE", &url, &[], &[])?;
        if is_success(response.status) || response.status == 404 || response.status == 410 {
            return Ok(());
        }
        Err(classified_error(&response, Phase::Write))
    }

    fn get_catalog_manifest(&self) -> Result<Option<CatalogManifestRemote>, RemoteError> {
        let url = format!("{}/{}", self.dir_url, encode_path(CATALOG_MANIFEST_PATH));
        let response = self.send("GET", &url, &[], &[])?;
        match response.status {
            404 | 410 => Ok(None),
            status if is_success(status) => {
                let etag = sha256_hex(&response.body);
                Ok(Some(CatalogManifestRemote {
                    manifest_bytes: response.body,
                    etag,
                }))
            }
            _ => Err(classified_error(&response, Phase::Read)),
        }
    }

    fn catalog_remote_fingerprint(&self) -> String {
        format!(
            "webdav|{}|{}",
            self.config.url.trim().trim_end_matches('/'),
            self.config.directory
        )
    }

    fn put_catalog_manifest(
        &self,
        manifest_bytes: &[u8],
        _expected_etag: Option<&str>,
    ) -> Result<CatalogPutOutcome, RemoteError> {
        let manifest = parse_catalog_manifest(manifest_bytes, None)
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let bytes = canonical_manifest_json(&manifest).into_bytes();
        let etag = sha256_hex(&bytes);
        self.ensure_collections()?;
        let url = format!("{}/{}", self.dir_url, encode_path(CATALOG_MANIFEST_PATH));
        let headers = [("Content-Type", "application/json")];
        let mut response = self.send("PUT", &url, &bytes, &headers)?;
        if response.status == 404 || response.status == 409 {
            self.ensure_dir_chain()?;
            self.mkcol(&format!("{}/catalog", self.dir_url))?;
            response = self.send("PUT", &url, &bytes, &headers)?;
        }
        if !is_success(response.status) {
            return Err(classified_error(&response, Phase::Write));
        }
        // WebDAV 固定路径覆盖写；写后回读校验 etag，发现并发覆盖则交给引擎按冲突处理。
        match self.get_catalog_manifest()? {
            Some(current) if current.etag == etag && current.manifest_bytes == bytes => {
                Ok(CatalogPutOutcome::Stored { etag })
            }
            Some(current) => {
                let current_etag = Some(current.etag.clone());
                Ok(CatalogPutOutcome::Conflict {
                    current: Some(current),
                    etag: current_etag,
                })
            }
            None => Ok(CatalogPutOutcome::Conflict {
                current: None,
                etag: None,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_host_detection_is_case_insensitive() {
        for url in [
            "http://127.0.0.1:8080/dav",
            "http://LOCALHOST/dav",
            "https://[::1]:8443/dav",
        ] {
            assert!(is_loopback_url(url), "{url} 应判定为回环");
        }
        for url in [
            "https://cloud.example/dav",
            "http://192.168.1.2/dav",
            "not a url",
            "",
        ] {
            assert!(!is_loopback_url(url), "{url} 不应判定为回环");
        }
    }

    #[test]
    fn base64_and_etag_helpers() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"alice:app-password"), "YWxpY2U6YXBwLXBhc3N3b3Jk");
        assert_eq!(normalize_etag("\"etag-1\"").as_deref(), Some("etag-1"));
        assert_eq!(normalize_etag("W/\"weak-2\"").as_deref(), Some("weak-2"));
        assert_eq!(normalize_etag(" w/ \"weak-3\" ").as_deref(), Some("weak-3"));
        assert_eq!(normalize_etag("plain").as_deref(), Some("plain"));
        assert_eq!(normalize_etag("\"\""), None);
        assert_eq!(if_match_header("etag-1"), "\"etag-1\"");
        assert_eq!(if_match_header("*"), "*");
    }

    #[test]
    fn if_match_candidates_cover_bare_quoted_and_weak_etags() {
        // 带引号 ETag（RFC 服务器）：归一化后首选带引号强标签。
        let quoted = normalize_etag("\"etag-1\"").expect("quoted token");
        assert_eq!(quoted, "etag-1");
        assert_eq!(
            if_match_candidates(&quoted),
            vec!["\"etag-1\"".to_string(), "etag-1".to_string()]
        );
        assert_eq!(if_match_header("\"etag-1\""), "\"etag-1\"");
        // 裸 ETag（坚果云 22 字符无引号）：先带引号，412 时可回退原始裸形态。
        let bare = normalize_etag("0123456789abcdef012345").expect("bare token");
        assert_eq!(bare, "0123456789abcdef012345");
        assert_eq!(
            if_match_candidates(&bare),
            vec![
                "\"0123456789abcdef012345\"".to_string(),
                "0123456789abcdef012345".to_string()
            ]
        );
        // 弱 ETag：延续既有语义剥离 W/，仍按强标签带引号发送（不出现 W/）。
        let weak = normalize_etag("W/\"weak-2\"").expect("weak token");
        assert_eq!(weak, "weak-2");
        assert_eq!(
            if_match_candidates(&weak),
            vec!["\"weak-2\"".to_string(), "weak-2".to_string()]
        );
        assert_eq!(if_match_candidates("*"), vec!["*".to_string()]);
        assert!(if_match_candidates("  ").is_empty());
    }

    #[test]
    fn retry_after_parses_seconds_and_http_dates() {
        let now = chrono::DateTime::parse_from_rfc2822("Wed, 21 Oct 2015 07:28:00 GMT")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert_eq!(
            parse_retry_after_at(" 12 ", now),
            Some(Duration::from_secs(12))
        );
        assert_eq!(
            parse_retry_after_at("Wed, 21 Oct 2015 07:28:10 GMT", now),
            Some(Duration::from_secs(10))
        );
        assert_eq!(
            parse_retry_after_at("Wed, 21 Oct 2015 07:27:00 GMT", now),
            Some(Duration::from_secs(0))
        );
        assert_eq!(parse_retry_after_at("soon", now), None);
        assert_eq!(parse_retry_after_at("", now), None);
    }

    #[test]
    fn directory_normalization_rules() {
        assert_eq!(normalize_directory("").unwrap(), "/Fullfold");
        assert_eq!(normalize_directory("Fullfold").unwrap(), "/Fullfold");
        assert_eq!(
            normalize_directory("/中文 目录/同步/").unwrap(),
            "/中文 目录/同步"
        );
        assert!(normalize_directory("/").is_err());
        assert!(normalize_directory("/a/../b").is_err());
        assert!(normalize_directory("/a//b").is_err());
        assert!(normalize_directory("/a\\b").is_err());
        assert!(normalize_directory("C:/Users").is_err());
    }
}
