//! S3 兼容对象存储后端：AWS Signature Version 4 + `ureq`。
//!
//! 非回环 endpoint 统一走 [`crate::net::agent`] 以继承进程代理与超时；回环
//! endpoint（`127.0.0.1` / `localhost` / `::1`，如本地 MinIO 与测试 stub）改用
//! [`crate::net::direct_agent_with_timeouts`] 强制直连，避免系统代理劫持。支持
//! path-style（MinIO /
//! 本地 / IP / 显式端口）与 virtual-host（Cloudflare R2、OSS、COS 等）两种寻址。
//! 对象写入前校验键哈希与大小，头部写入优先使用条件头（`If-Match` /
//! `If-None-Match: *`），服务端不支持时退化为无条件 PUT + 回读校验；读到的
//! 弱 ETag（`W/...`）归一化为强 ETag 后再用于 `If-Match`（兼容 R2）。

use std::fmt;
use std::io::Read;
use std::time::Duration;

use hmac::{Hmac, Mac};
use sha2::Sha256;
use url::{Host, Url};

use crate::sync::catalog::{canonical_manifest_json, parse_catalog_manifest, CATALOG_MANIFEST_PATH};
use crate::sync::protocol::{
    sha256_hex, verify_object_for_key, Head, ObjectKey, CHUNK_SIZE_BYTES, CHUNK_THRESHOLD_BYTES,
    HEAD_FILE_NAME,
};
use crate::sync::remote::{
    CatalogManifestRemote, CatalogPutOutcome, HeadRef, RemoteError, RemoteErrorKind, SyncRemote,
};

const ALGORITHM: &str = "AWS4-HMAC-SHA256";
const SERVICE: &str = "s3";
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;
const PROBE_BODY: &[u8] = b"fullfold-probe";

/// S3 兼容存储配置；`Debug` 输出对凭证脱敏，绝不打印 Secret Key。
#[derive(Clone, PartialEq, Eq)]
pub struct S3Config {
    /// 服务地址（必须为 `http://` 或 `https://` URL）。
    pub endpoint: String,
    /// 存储桶名称。
    pub bucket: String,
    /// 区域（默认 `"auto"`，R2 等兼容服务常用）。
    pub region: String,
    /// Access Key ID。
    pub access_key_id: String,
    /// Secret Key（`Debug` 始终脱敏）。
    pub secret_key: String,
    /// 同步对象前缀（默认 `"fullfold"`，构造后端时去掉首尾 `/`）。
    pub prefix: String,
    /// 强制覆盖寻址方式：`Some(true)` path-style，`Some(false)` virtual-host。
    pub path_style: Option<bool>,
}

impl Default for S3Config {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            bucket: String::new(),
            region: "auto".to_string(),
            access_key_id: String::new(),
            secret_key: String::new(),
            prefix: "fullfold".to_string(),
            path_style: None,
        }
    }
}

impl S3Config {
    /// 以端点、桶名与凭证构造（区域默认 `auto`、前缀默认 `fullfold`）。
    pub fn new(
        endpoint: impl Into<String>,
        bucket: impl Into<String>,
        access_key_id: impl Into<String>,
        secret_key: impl Into<String>,
    ) -> Self {
        Self {
            endpoint: endpoint.into(),
            bucket: bucket.into(),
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

    /// 强制指定寻址方式。
    pub fn with_path_style(mut self, path_style: bool) -> Self {
        self.path_style = Some(path_style);
        self
    }
}

impl fmt::Debug for S3Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("S3Config")
            .field("endpoint", &self.endpoint)
            .field("bucket", &self.bucket)
            .field("region", &self.region)
            .field("access_key_id", &"<redacted>")
            .field("secret_key", &"<redacted>")
            .field("prefix", &self.prefix)
            .field("path_style", &self.path_style)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Endpoint {
    scheme: String,
    host_header: String,
    path_style: bool,
    base_path: String,
    bucket: String,
    prefix: String,
}

impl Endpoint {
    fn uri_for_key(&self, s3_key: &str) -> String {
        let mut path = self.base_path.clone();
        if self.path_style {
            path.push('/');
            path.push_str(&encode_segment(&self.bucket));
        }
        path.push('/');
        path.push_str(&encode_path(s3_key));
        path
    }

    fn object_uri(&self, rel_path: &str) -> String {
        let key = if self.prefix.is_empty() {
            rel_path.to_string()
        } else {
            format!("{}/{}", self.prefix, rel_path)
        };
        self.uri_for_key(&key)
    }

    fn bucket_uri(&self) -> String {
        let mut path = self.base_path.clone();
        path.push('/');
        if self.path_style {
            path.push_str(&encode_segment(&self.bucket));
        }
        path
    }
}

fn config_error(message: impl Into<String>) -> RemoteError {
    RemoteError::new(RemoteErrorKind::Config(message.into()))
}

fn normalize_prefix(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('/').trim();
    if trimmed.is_empty() {
        "fullfold".to_string()
    } else {
        trimmed.to_string()
    }
}

fn resolve_endpoint(config: &S3Config) -> Result<Endpoint, RemoteError> {
    let url = Url::parse(config.endpoint.trim())
        .map_err(|_| config_error("Endpoint 不是合法 URL，请填写 http(s):// 地址。"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(config_error("Endpoint 必须以 http:// 或 https:// 开头。"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(config_error("Endpoint 不能包含用户名或密码。"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(config_error("Endpoint 不能带查询参数或锚点。"));
    }
    let host = url
        .host_str()
        .ok_or_else(|| config_error("Endpoint 缺少主机名。"))?
        .to_string();
    let bucket = config.bucket.trim().to_string();
    let path_style = match config.path_style {
        Some(force) => force,
        None => {
            let host_lower = host.to_ascii_lowercase();
            let is_local = host_lower == "localhost" || host_lower.ends_with(".localhost");
            let is_ip = matches!(url.host(), Some(Host::Ipv4(_)) | Some(Host::Ipv6(_)));
            is_local || is_ip || url.port().is_some()
        }
    };
    let final_host = if path_style {
        host
    } else {
        let bucket_lower = bucket.to_ascii_lowercase();
        let host_lower = host.to_ascii_lowercase();
        if host_lower.starts_with(&format!("{bucket_lower}.")) {
            host
        } else {
            format!("{bucket}.{host}")
        }
    };
    let port_suffix = url
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    let host_header = format!("{final_host}{port_suffix}");
    let raw_path = url.path().trim_end_matches('/');
    let base_path = if raw_path == "/" {
        String::new()
    } else {
        raw_path.to_string()
    };
    Ok(Endpoint {
        scheme: url.scheme().to_string(),
        host_header,
        path_style,
        base_path,
        bucket,
        prefix: config.prefix.clone(),
    })
}

/// S3 兼容远端；`Debug` 输出脱敏，不包含凭证。
pub struct S3Remote {
    config: S3Config,
    endpoint: Endpoint,
    agent: ureq::Agent,
}

impl fmt::Debug for S3Remote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("S3Remote")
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Read,
    Write,
}

/// 将 ETag 归一化为可放进条件头（`If-Match`）的强 ETag 形式：去除首尾空白
/// 与大小写不敏感的弱校验前缀 `W/`；归一化后为空则返回 `None`。
///
/// 真实 R2/S3 兼容端点在 `GET head.json` 上可能返回弱 ETag（`W/"<md5>"`），
/// 直接把弱 ETag 放进 `If-Match` 会被判定为不匹配并返回 `412`。
fn normalize_conditional_etag(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let strong = if trimmed
        .get(..2)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("W/"))
    {
        trimmed[2..].trim()
    } else {
        trimmed
    };
    (!strong.is_empty()).then(|| strong.to_string())
}

fn is_success(status: u16) -> bool {
    (200..300).contains(&status)
}

/// 判定 endpoint 主机是否为回环（`127.0.0.1` / `::1` / `localhost`，忽略大小写）。
/// 非法 URL 返回 `false`，由后续校验给出配置错误。
fn is_loopback_endpoint(raw: &str) -> bool {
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

impl S3Remote {
    /// 按配置构造后端：非回环 endpoint 使用 [`crate::net::agent`]（继承代理与
    /// 超时）；回环 endpoint（`127.0.0.1`、`::1`、`localhost`，忽略大小写，
    /// 如本地 MinIO）使用 [`crate::net::direct_agent_with_timeouts`] 强制直连，
    /// 避免系统代理劫持本地服务或测试 stub。
    pub fn new(config: S3Config) -> Result<Self, RemoteError> {
        let agent = if is_loopback_endpoint(&config.endpoint) {
            crate::net::direct_agent_with_timeouts(
                crate::net::CONNECT_TIMEOUT,
                crate::net::READ_TIMEOUT,
                3,
            )
        } else {
            crate::net::agent()
        };
        Self::with_agent(config, agent)
    }

    /// 使用调用方提供的 `ureq::Agent` 构造（测试回环直连或自定义超时用）。
    pub fn with_agent(config: S3Config, agent: ureq::Agent) -> Result<Self, RemoteError> {
        let mut normalized = config;
        normalized.endpoint = normalized.endpoint.trim().to_string();
        normalized.bucket = normalized.bucket.trim().to_string();
        normalized.region = normalized.region.trim().to_string();
        if normalized.region.is_empty() {
            normalized.region = "auto".to_string();
        }
        normalized.prefix = normalize_prefix(&normalized.prefix);
        if normalized.bucket.is_empty() {
            return Err(config_error("存储桶名称不能为空。"));
        }
        if normalized.bucket.contains('/') {
            return Err(config_error("存储桶名称不能包含 /。"));
        }
        if normalized.access_key_id.trim().is_empty() || normalized.secret_key.is_empty() {
            return Err(config_error("Access Key ID 和 Secret Key 不能为空。"));
        }
        let endpoint = resolve_endpoint(&normalized)?;
        Ok(Self {
            config: normalized,
            endpoint,
            agent,
        })
    }

    /// 归一化后的当前配置（只读）。
    pub fn config(&self) -> &S3Config {
        &self.config
    }

    fn send(
        &self,
        method: &str,
        rel_path: Option<&str>,
        query: &str,
        body: &[u8],
        headers: &[(&str, &str)],
    ) -> Result<RawResponse, RemoteError> {
        let canonical_uri = match rel_path {
            Some(rel) => self.endpoint.object_uri(rel),
            None => self.endpoint.bucket_uri(),
        };
        let payload_sha = sha256_hex(body);
        let amz_date = chrono::Utc::now()
            .format("%Y%m%dT%H%M%SZ")
            .to_string();
        let authorization = sigv4_authorization(&SigV4Input {
            method,
            canonical_uri: &canonical_uri,
            canonical_query: query,
            host: &self.endpoint.host_header,
            payload_sha256: &payload_sha,
            amz_date: &amz_date,
            region: &self.config.region,
            access_key_id: self.config.access_key_id.trim(),
            secret_key: &self.config.secret_key,
            extra_headers: &[],
        });
        let mut url = format!(
            "{}://{}{}",
            self.endpoint.scheme, self.endpoint.host_header, canonical_uri
        );
        if !query.is_empty() {
            url.push('?');
            url.push_str(query);
        }
        let mut request = self.agent.request(method, &url);
        for (name, value) in headers {
            request = request.set(name, value);
        }
        request = request
            .set("x-amz-date", &amz_date)
            .set("x-amz-content-sha256", &payload_sha)
            .set("Authorization", &authorization);
        let result = if matches!(method, "GET" | "HEAD" | "DELETE") {
            request.call()
        } else {
            request.send_bytes(body)
        };
        let response = match result {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(ureq::Error::Transport(_)) => {
                return Err(RemoteError::new(RemoteErrorKind::Network));
            }
        };
        let status = response.status();
        let etag = response.header("etag").map(str::to_string);
        let retry_after = response.header("retry-after").and_then(parse_retry_after);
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
            body: response_body,
        })
    }

    fn get_head_with_retry(&self) -> Result<Option<HeadRef>, RemoteError> {
        let mut last_error = None;
        for attempt in 0..3 {
            match self.get_head() {
                Ok(head) => return Ok(head),
                Err(error) if error.is_retryable() && attempt < 2 => last_error = Some(error),
                Err(error) => return Err(error),
            }
        }
        Err(last_error.unwrap_or_else(|| RemoteError::new(RemoteErrorKind::Server { status: 503 })))
    }

    fn verify_head_after_write(&self, new: &Head) -> Result<HeadRef, RemoteError> {
        let current = self.get_head_with_retry()?;
        match current {
            Some(current) if current.head == *new => Ok(current),
            other => Err(RemoteError::new(RemoteErrorKind::Conflict { current: other })),
        }
    }

    fn put_raw_with_retry(
        &self,
        rel_path: &str,
        body: &[u8],
        headers: &[(&str, &str)],
    ) -> Result<(), RemoteError> {
        let mut last_error = None;
        for attempt in 0..3 {
            let response = match self.send("PUT", Some(rel_path), "", body, headers) {
                Ok(response) => response,
                Err(error) if error.is_retryable() && attempt < 2 => {
                    last_error = Some(error);
                    continue;
                }
                Err(error) => return Err(error),
            };
            if is_success(response.status) {
                return Ok(());
            }
            let error = http_error(&response, Phase::Write);
            if error.is_retryable() && attempt < 2 {
                last_error = Some(error);
                continue;
            }
            return Err(error);
        }
        Err(last_error.unwrap_or_else(|| RemoteError::new(RemoteErrorKind::Server { status: 503 })))
    }

    fn put_head_unconditional(
        &self,
        expected: Option<&HeadRef>,
        new: &Head,
        body: &[u8],
    ) -> Result<HeadRef, RemoteError> {
        // 服务端不支持条件头：先校验 expected 尚未过期，再无条件下写，最后回读确认。
        let current = self.get_head_with_retry()?;
        if !head_matches_expected(current.as_ref(), expected) {
            return Err(RemoteError::new(RemoteErrorKind::Conflict { current }));
        }
        self.put_raw_with_retry(
            HEAD_FILE_NAME,
            body,
            &[("Content-Type", "application/json")],
        )?;
        let readback = self.get_head_with_retry()?;
        match readback {
            Some(current) if current.head == *new => Ok(current),
            other => Err(RemoteError::new(RemoteErrorKind::Conflict { current: other })),
        }
    }

    fn put_probe_and_cleanup(&self, probe_rel: &str) -> Result<(), RemoteError> {
        let put = self.send(
            "PUT",
            Some(probe_rel),
            "",
            PROBE_BODY,
            &[("Content-Type", "application/octet-stream")],
        )?;
        if !is_success(put.status) {
            let code = response_code(&put);
            let kind = if put.status == 403 || code == "AccessDenied" {
                RemoteErrorKind::Permission
            } else {
                classify_error(put.status, &code, put.retry_after, Phase::Write)
            };
            return Err(RemoteError::new(kind));
        }
        let delete = self.send("DELETE", Some(probe_rel), "", &[], &[])?;
        if !is_success(delete.status) && delete.status != 404 {
            let code = response_code(&delete);
            let kind = if delete.status == 403 || code == "AccessDenied" {
                RemoteErrorKind::Permission
            } else {
                classify_error(delete.status, &code, delete.retry_after, Phase::Write)
            };
            return Err(RemoteError::new(kind));
        }
        Ok(())
    }
}

impl SyncRemote for S3Remote {
    fn test_connection(&self) -> Result<(), RemoteError> {
        let list = self.send("GET", None, "list-type=2&max-keys=0", b"", &[])?;
        if !is_success(list.status) {
            return Err(http_error(&list, Phase::Read));
        }
        let probe_rel = format!(".fullfold-probe-{}", crate::util::new_ulid());
        self.put_probe_and_cleanup(&probe_rel)
    }

    fn test_connection_readonly(&self) -> Result<(), RemoteError> {
        // 只读探测：列桶（max-keys=0）与读取 head.json；绝不 PUT/DELETE 或建桶。
        let list = self.send("GET", None, "list-type=2&max-keys=0", b"", &[])?;
        if !is_success(list.status) {
            return Err(http_error(&list, Phase::Read));
        }
        // 404 视为空库成功；401/403 按读取阶段分类为 Auth/Permission 错误。
        let _ = self.get_head()?;
        Ok(())
    }

    fn get_head(&self) -> Result<Option<HeadRef>, RemoteError> {
        let response = self.send("GET", Some(HEAD_FILE_NAME), "", &[], &[])?;
        if response.status == 404 {
            if response_code(&response) == "NoSuchBucket" {
                return Err(RemoteError::new(RemoteErrorKind::BucketNotFound));
            }
            return Ok(None);
        }
        if !is_success(response.status) {
            return Err(http_error(&response, Phase::Read));
        }
        let head = Head::parse(&response.body)
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        Ok(Some(HeadRef {
            head,
            token: response
                .etag
                .as_deref()
                .and_then(normalize_conditional_etag),
        }))
    }

    fn put_head(&self, expected: Option<&HeadRef>, new: &Head) -> Result<HeadRef, RemoteError> {
        new.validate()
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let body = new.to_json_bytes();
        let conditional: Option<(&str, String)> = match expected {
            None => Some(("If-None-Match", "*".to_string())),
            Some(current) => current
                .token
                .as_deref()
                .and_then(normalize_conditional_etag)
                .map(|token| ("If-Match", token)),
        };
        if let Some((header_name, header_value)) = conditional {
            let headers = [
                ("Content-Type", "application/json"),
                (header_name, header_value.as_str()),
            ];
            let response =
                self.send("PUT", Some(HEAD_FILE_NAME), "", &body, &headers)?;
            if response.status == 412 || response.status == 409 {
                let current = self.get_head().ok().flatten();
                return Err(RemoteError::new(RemoteErrorKind::Conflict { current }));
            }
            if is_success(response.status) {
                if let Some(token) = response
                    .etag
                    .as_deref()
                    .and_then(normalize_conditional_etag)
                {
                    return Ok(HeadRef {
                        head: new.clone(),
                        token: Some(token),
                    });
                }
                return self.verify_head_after_write(new);
            }
            let code = response_code(&response);
            if !conditional_unsupported(response.status, &code) {
                return Err(http_error(&response, Phase::Write));
            }
        }
        self.put_head_unconditional(expected, new, &body)
    }

    fn object_exists(&self, key: &ObjectKey) -> Result<bool, RemoteError> {
        key.validate()
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let response = self.send("HEAD", Some(&key.relative_path()), "", &[], &[])?;
        if response.status == 404 {
            return Ok(false);
        }
        if is_success(response.status) {
            return Ok(true);
        }
        Err(http_error(&response, Phase::Read))
    }

    fn get_object(&self, key: &ObjectKey) -> Result<Option<Vec<u8>>, RemoteError> {
        key.validate()
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let response = self.send("GET", Some(&key.relative_path()), "", &[], &[])?;
        if response.status == 404 {
            if response_code(&response) == "NoSuchBucket" {
                return Err(RemoteError::new(RemoteErrorKind::BucketNotFound));
            }
            return Ok(None);
        }
        if !is_success(response.status) {
            return Err(http_error(&response, Phase::Read));
        }
        verify_object_for_key(key, &response.body)
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        Ok(Some(response.body))
    }

    fn put_object(&self, key: &ObjectKey, bytes: &[u8]) -> Result<(), RemoteError> {
        key.validate()
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let size = bytes.len() as u64;
        match key {
            ObjectKey::Blob(_) => {
                if size > CHUNK_THRESHOLD_BYTES {
                    return Err(RemoteError::protocol(format!(
                        "Blob 超过 {CHUNK_THRESHOLD_BYTES} 字节上限，应改用分块"
                    )));
                }
            }
            ObjectKey::Chunk(_) => {
                if size == 0 || size > CHUNK_SIZE_BYTES {
                    return Err(RemoteError::protocol(format!(
                        "Chunk 大小非法：{size} 字节"
                    )));
                }
            }
            ObjectKey::FileIndex(_) | ObjectKey::Tree(_) | ObjectKey::Commit(_) => {
                if size > MAX_RESPONSE_BYTES {
                    return Err(RemoteError::protocol(format!(
                        "JSON 对象超过 {MAX_RESPONSE_BYTES} 字节上限"
                    )));
                }
            }
        }
        verify_object_for_key(key, bytes)
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let response = self.send(
            "PUT",
            Some(&key.relative_path()),
            "",
            bytes,
            &[("Content-Type", "application/octet-stream")],
        )?;
        if !is_success(response.status) {
            return Err(http_error(&response, Phase::Write));
        }
        Ok(())
    }

    fn delete_object(&self, key: &ObjectKey) -> Result<(), RemoteError> {
        key.validate()
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let response = self.send("DELETE", Some(&key.relative_path()), "", &[], &[])?;
        if is_success(response.status) || response.status == 404 {
            return Ok(());
        }
        Err(http_error(&response, Phase::Write))
    }

    fn get_catalog_manifest(&self) -> Result<Option<CatalogManifestRemote>, RemoteError> {
        let response = self.send("GET", Some(CATALOG_MANIFEST_PATH), "", &[], &[])?;
        if response.status == 404 {
            if response_code(&response) == "NoSuchBucket" {
                return Err(RemoteError::new(RemoteErrorKind::BucketNotFound));
            }
            return Ok(None);
        }
        if !is_success(response.status) {
            return Err(http_error(&response, Phase::Read));
        }
        let etag = sha256_hex(&response.body);
        Ok(Some(CatalogManifestRemote {
            manifest_bytes: response.body,
            etag,
        }))
    }

    fn catalog_remote_fingerprint(&self) -> String {
        format!(
            "s3|{}|{}|{}|{}",
            self.config.endpoint.trim().trim_end_matches('/'),
            self.config.bucket,
            self.config.prefix,
            self.config.region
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
        self.put_raw_with_retry(
            CATALOG_MANIFEST_PATH,
            &bytes,
            &[("Content-Type", "application/json")],
        )?;
        // S3 固定路径覆盖写；写后回读校验 etag，发现并发覆盖则交给引擎按冲突处理。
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

struct SigV4Input<'a> {
    method: &'a str,
    canonical_uri: &'a str,
    canonical_query: &'a str,
    host: &'a str,
    payload_sha256: &'a str,
    amz_date: &'a str,
    region: &'a str,
    access_key_id: &'a str,
    secret_key: &'a str,
    extra_headers: &'a [(&'a str, &'a str)],
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC 接受任意长度密钥");
    mac.update(data);
    let bytes = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    out
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 15) as usize] as char);
    }
    out
}

fn sigv4_authorization(input: &SigV4Input<'_>) -> String {
    let mut headers: Vec<(String, String)> = vec![
        ("host".to_string(), input.host.to_string()),
        (
            "x-amz-content-sha256".to_string(),
            input.payload_sha256.to_string(),
        ),
        ("x-amz-date".to_string(), input.amz_date.to_string()),
    ];
    for (name, value) in input.extra_headers {
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
    }
    headers.sort_by(|a, b| a.0.cmp(&b.0));
    let canonical_headers: String = headers
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect();
    let signed_headers = headers
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(";");
    let canonical_request = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        input.method,
        input.canonical_uri,
        input.canonical_query,
        canonical_headers,
        signed_headers,
        input.payload_sha256
    );
    let date = input.amz_date.get(..8).unwrap_or(input.amz_date);
    let scope = format!("{date}/{}/{}", input.region, SERVICE);
    let scope = format!("{scope}/aws4_request");
    let string_to_sign = format!(
        "{ALGORITHM}\n{}\n{}\n{}",
        input.amz_date,
        scope,
        sha256_hex(canonical_request.as_bytes())
    );
    let k_date = hmac_sha256(
        format!("AWS4{}", input.secret_key).as_bytes(),
        date.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, input.region.as_bytes());
    let k_service = hmac_sha256(&k_region, SERVICE.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex_lower(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));
    format!(
        "{ALGORITHM} Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        input.access_key_id
    )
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
    path.split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn parse_retry_after(value: &str) -> Option<Duration> {
    value
        .trim()
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

fn xml_tag_value(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let rest = &xml[start..];
    let end = rest.find(&close)?;
    Some(unescape_xml(rest[..end].trim()))
}

fn unescape_xml(input: &str) -> String {
    input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn response_code(response: &RawResponse) -> String {
    let text = String::from_utf8_lossy(&response.body);
    xml_tag_value(&text, "Code").unwrap_or_default()
}

fn http_error(response: &RawResponse, phase: Phase) -> RemoteError {
    let code = response_code(response);
    RemoteError::new(classify_error(
        response.status,
        &code,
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

fn conditional_unsupported(status: u16, code: &str) -> bool {
    if !matches!(status, 400 | 501) {
        return false;
    }
    !matches!(
        code,
        "InvalidAccessKeyId"
            | "SignatureDoesNotMatch"
            | "AccessDenied"
            | "NoSuchBucket"
            | "RequestTimeTooSkewed"
            | "RequestExpired"
            | "QuotaExceeded"
            | "SlowDown"
            | "AuthorizationHeaderMalformed"
    )
}

fn classify_error(
    status: u16,
    code: &str,
    retry_after: Option<Duration>,
    phase: Phase,
) -> RemoteErrorKind {
    match code {
        "NoSuchBucket" => return RemoteErrorKind::BucketNotFound,
        "InvalidAccessKeyId"
        | "SignatureDoesNotMatch"
        | "AuthorizationHeaderMalformed"
        | "ExpiredToken"
        | "InvalidToken"
        | "TokenRefreshRequired" => return RemoteErrorKind::Auth,
        "RequestTimeTooSkewed" | "RequestExpired" => return RemoteErrorKind::ClockSkew,
        "AccessDenied" | "AllAccessDisabled" | "AccountProblem" => {
            return RemoteErrorKind::Permission
        }
        "SlowDown" | "RequestLimitExceeded" | "TooManyRequests" => {
            return RemoteErrorKind::RateLimited { retry_after }
        }
        "QuotaExceeded" | "StorageQuotaExceeded" | "InsufficientStorage" => {
            return RemoteErrorKind::QuotaExceeded
        }
        _ => {}
    }
    match status {
        401 => RemoteErrorKind::Auth,
        403 => match phase {
            Phase::Write => RemoteErrorKind::Permission,
            Phase::Read => RemoteErrorKind::Auth,
        },
        404 => RemoteErrorKind::BucketNotFound,
        429 => RemoteErrorKind::RateLimited { retry_after },
        503 if retry_after.is_some() => RemoteErrorKind::RateLimited { retry_after },
        507 => RemoteErrorKind::QuotaExceeded,
        500..=599 => RemoteErrorKind::Server { status },
        _ => {
            if code.is_empty() {
                RemoteErrorKind::Protocol(format!("HTTP {status}"))
            } else {
                RemoteErrorKind::Protocol(format!("HTTP {status}（{code}）"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_conditional_etag_strips_weak_prefix() {
        assert_eq!(
            normalize_conditional_etag("W/\"abc\"").as_deref(),
            Some("\"abc\"")
        );
        assert_eq!(
            normalize_conditional_etag("w/\"abc\"").as_deref(),
            Some("\"abc\"")
        );
        assert_eq!(
            normalize_conditional_etag("  W/\"abc\"  ").as_deref(),
            Some("\"abc\"")
        );
        assert_eq!(
            normalize_conditional_etag(" W/ \"abc\" ").as_deref(),
            Some("\"abc\"")
        );
        assert_eq!(
            normalize_conditional_etag("\"abc\"").as_deref(),
            Some("\"abc\"")
        );
        assert_eq!(
            normalize_conditional_etag("  \"abc\"  ").as_deref(),
            Some("\"abc\"")
        );
        assert_eq!(normalize_conditional_etag(""), None);
        assert_eq!(normalize_conditional_etag("   "), None);
        assert_eq!(normalize_conditional_etag("W/"), None);
        assert_eq!(normalize_conditional_etag("w/   "), None);
    }

    #[test]
    fn loopback_endpoint_detection_is_case_insensitive() {
        for endpoint in [
            "http://127.0.0.1:9000",
            "http://LOCALHOST:9000",
            "https://[::1]:9000",
        ] {
            assert!(is_loopback_endpoint(endpoint), "{endpoint} 应判定为回环");
        }
        for endpoint in [
            "https://s3.example.com",
            "http://192.168.1.2:9000",
            "not a url",
            "",
        ] {
            assert!(!is_loopback_endpoint(endpoint), "{endpoint} 不应判定为回环");
        }
    }

    #[test]
    fn sigv4_matches_aws_get_object_example() {
        // AWS S3 官方文档「Example: GET Object」向量；AKIA 前缀分段拼接避免被密钥扫描误伤。
        let access_key = ["AKIA", "IOSFODNN7EXAMPLE"].concat();
        let secret = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";
        let payload = sha256_hex(b"");
        let auth = sigv4_authorization(&SigV4Input {
            method: "GET",
            canonical_uri: "/test.txt",
            canonical_query: "",
            host: "examplebucket.s3.amazonaws.com",
            payload_sha256: &payload,
            amz_date: "20130524T000000Z",
            region: "us-east-1",
            access_key_id: &access_key,
            secret_key: secret,
            extra_headers: &[("Range", "bytes=0-9")],
        });
        let expected = format!(
            "AWS4-HMAC-SHA256 Credential={access_key}/20130524/us-east-1/s3/aws4_request, \
             SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, \
             Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
        assert_eq!(auth, expected);

        let three = sigv4_authorization(&SigV4Input {
            method: "GET",
            canonical_uri: "/test.txt",
            canonical_query: "",
            host: "examplebucket.s3.amazonaws.com",
            payload_sha256: &payload,
            amz_date: "20130524T000000Z",
            region: "us-east-1",
            access_key_id: &access_key,
            secret_key: secret,
            extra_headers: &[],
        });
        assert!(three.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date,"));
        let changed = sigv4_authorization(&SigV4Input {
            method: "GET",
            canonical_uri: "/test.txt",
            canonical_query: "",
            host: "examplebucket.s3.amazonaws.com",
            payload_sha256: &sha256_hex(b"x"),
            amz_date: "20130524T000000Z",
            region: "us-east-1",
            access_key_id: &access_key,
            secret_key: secret,
            extra_headers: &[],
        });
        assert_ne!(three, changed);
    }

    #[test]
    fn encoding_and_addressing() {
        assert_eq!(
            encode_path("fullfold/my prefix/中文/文件 名.txt"),
            "fullfold/my%20prefix/%E4%B8%AD%E6%96%87/%E6%96%87%E4%BB%B6%20%E5%90%8D.txt"
        );
        let local = S3Remote::new(S3Config::new(
            "http://127.0.0.1:9000",
            "my-bucket",
            "alice-access",
            "alice-secret",
        ))
        .unwrap();
        assert!(local.endpoint.path_style);
        assert_eq!(local.endpoint.host_header, "127.0.0.1:9000");
        assert_eq!(
            local.endpoint.object_uri("o/abc"),
            "/my-bucket/fullfold/o/abc"
        );
        assert_eq!(local.endpoint.bucket_uri(), "/my-bucket");

        let r2 = S3Remote::new(
            S3Config::new(
                "https://account.r2.cloudflarestorage.com/",
                "my-bucket",
                "alice-access",
                "alice-secret",
            )
            .with_region("auto")
            .with_prefix("/ 中文 目录 /"),
        )
        .unwrap();
        assert!(!r2.endpoint.path_style);
        assert_eq!(
            r2.endpoint.host_header,
            "my-bucket.account.r2.cloudflarestorage.com"
        );
        assert_eq!(
            r2.endpoint.object_uri("t/abc"),
            "/%E4%B8%AD%E6%96%87%20%E7%9B%AE%E5%BD%95/t/abc"
        );
        assert_eq!(r2.endpoint.bucket_uri(), "/");

        let already = S3Remote::new(S3Config::new(
            "https://my-bucket.s3.example.com",
            "my-bucket",
            "alice-access",
            "alice-secret",
        ))
        .unwrap();
        assert_eq!(
            already.endpoint.host_header,
            "my-bucket.s3.example.com"
        );

        let forced = S3Remote::new(
            S3Config::new(
                "https://s3.example.com:8443",
                "my-bucket",
                "alice-access",
                "alice-secret",
            )
            .with_path_style(true),
        )
        .unwrap();
        assert!(forced.endpoint.path_style);
        assert_eq!(forced.endpoint.host_header, "s3.example.com:8443");
        assert_eq!(
            forced.endpoint.object_uri("head.json"),
            "/my-bucket/fullfold/head.json"
        );
    }

    #[test]
    fn config_validation_and_secret_redaction() {
        let bad_endpoint = S3Remote::new(S3Config::new(
            "ftp://example.com",
            "bucket",
            "alice-access",
            "alice-secret",
        ));
        assert!(matches!(
            bad_endpoint.unwrap_err().kind,
            RemoteErrorKind::Config(_)
        ));
        assert!(matches!(
            S3Remote::new(S3Config::new("https://example.com", "", "a", "b"))
                .unwrap_err()
                .kind,
            RemoteErrorKind::Config(_)
        ));
        assert!(matches!(
            S3Remote::new(S3Config::new("https://example.com", "bucket", " ", "b"))
                .unwrap_err()
                .kind,
            RemoteErrorKind::Config(_)
        ));
        let config = S3Config::new(
            "https://example.com",
            "bucket",
            "alice-access-key",
            "super-secret-key-value",
        );
        let debug_config = format!("{config:?}");
        assert!(!debug_config.contains("super-secret-key-value"));
        assert!(!debug_config.contains("alice-access-key"));
        let remote = S3Remote::new(config).unwrap();
        let debug_remote = format!("{remote:?}");
        assert!(!debug_remote.contains("super-secret-key-value"));
        assert_eq!(remote.config().prefix, "fullfold");
        assert_eq!(remote.config().region, "auto");
    }

    #[test]
    fn xml_codes_and_error_classification() {
        let body = b"<?xml version=\"1.0\"?><Error><Code>NoSuchBucket</Code><Message>x &amp; y</Message></Error>";
        let text = String::from_utf8_lossy(body);
        assert_eq!(xml_tag_value(&text, "Code").as_deref(), Some("NoSuchBucket"));
        assert_eq!(xml_tag_value(&text, "Message").as_deref(), Some("x & y"));
        assert_eq!(parse_retry_after(" 12 "), Some(Duration::from_secs(12)));
        assert_eq!(parse_retry_after("soon"), None);

        let rate = classify_error(
            503,
            "SlowDown",
            Some(Duration::from_secs(5)),
            Phase::Read,
        );
        assert_eq!(
            rate,
            RemoteErrorKind::RateLimited {
                retry_after: Some(Duration::from_secs(5))
            }
        );
        assert_eq!(
            classify_error(403, "InvalidAccessKeyId", None, Phase::Write),
            RemoteErrorKind::Auth
        );
        assert_eq!(
            classify_error(403, "AccessDenied", None, Phase::Read),
            RemoteErrorKind::Permission
        );
        assert_eq!(
            classify_error(403, "", None, Phase::Write),
            RemoteErrorKind::Permission
        );
        assert_eq!(
            classify_error(403, "", None, Phase::Read),
            RemoteErrorKind::Auth
        );
        assert_eq!(
            classify_error(404, "NoSuchBucket", None, Phase::Read),
            RemoteErrorKind::BucketNotFound
        );
        assert_eq!(
            classify_error(403, "RequestTimeTooSkewed", None, Phase::Read),
            RemoteErrorKind::ClockSkew
        );
        assert_eq!(
            classify_error(503, "", Some(Duration::from_secs(7)), Phase::Read),
            RemoteErrorKind::RateLimited {
                retry_after: Some(Duration::from_secs(7))
            }
        );
        assert_eq!(
            classify_error(503, "ServiceUnavailable", Some(Duration::from_secs(2)), Phase::Write),
            RemoteErrorKind::RateLimited {
                retry_after: Some(Duration::from_secs(2))
            }
        );
        assert_eq!(
            classify_error(503, "", None, Phase::Read),
            RemoteErrorKind::Server { status: 503 }
        );
        assert_eq!(
            classify_error(429, "", Some(Duration::from_secs(3)), Phase::Write),
            RemoteErrorKind::RateLimited {
                retry_after: Some(Duration::from_secs(3))
            }
        );
        assert_eq!(classify_error(507, "", None, Phase::Write), RemoteErrorKind::QuotaExceeded);
        assert_eq!(classify_error(500, "", None, Phase::Write), RemoteErrorKind::Server { status: 500 });
        assert_eq!(
            classify_error(400, "AccessDenied", None, Phase::Write),
            RemoteErrorKind::Permission
        );
        assert!(conditional_unsupported(501, "NotImplemented"));
        assert!(conditional_unsupported(400, "InvalidArgument"));
        assert!(!conditional_unsupported(400, "SignatureDoesNotMatch"));
        assert!(!conditional_unsupported(403, "AccessDenied"));
    }
}
