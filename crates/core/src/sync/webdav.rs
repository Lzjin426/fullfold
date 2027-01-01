//! 最小 WebDAV 存储适配：复用统一网络超时/代理出口，按对象键读写、递归列举，
//! 并为清单提供原子条件发布（强 ETag 用 If-Match；弱 ETag 以 WebDAV 写锁保护
//! “读取校验后写入”，不支持安全条件语义的服务器明确拒绝写）。
//!
//! 只读操作（`get`/`list`/`test_connection`）绝不创建远端目录或对象；写操作按需
//! MKCOL 缺失父目录。HTTPS 默认，仅本机回环地址允许明文 HTTP 测试。

use std::collections::{BTreeSet, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use quick_xml::events::Event;
use quick_xml::name::{Namespace, ResolveResult};
use quick_xml::{NsReader, Reader};
use sha2::{Digest, Sha256};
use url::{Host, Url};

use crate::api::{CloudSyncLibraryEntry, CloudSyncLibraryList, CoreError, Result};
use crate::sync::storage::{
    BoundedAttempt, BoundedObject, BoundedRead, ConditionalPut, PROBE_HTTP_TIMEOUT,
    PROBE_OBJECT_BYTES, SyncStorage, VersionedBytes, parse_retry_after, read_bounded_http_body,
    read_prefix, validate_key,
};
use crate::translate::redact_text;
use crate::util::hex_lower;

#[cfg(test)]
mod href_tests;

const DEFAULT_MAX_RETRIES: u32 = 3;
const RETRY_BASE_DELAY: Duration = Duration::from_millis(100);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(2);
const MAX_RETRY_AFTER: Duration = Duration::from_secs(2);
const PROPFIND_MAX_BYTES: usize = 16 * 1024 * 1024;
/// 非成功响应诊断正文的固定上限；与调用方共享余额共同封顶，
/// 实际读取字节回报给共享预算，余额不足时延期分类而不错判。
const ERROR_BODY_MAX_BYTES: usize = 64 * 1024;
const OBJECT_MAX_BYTES: usize = 300 * 1024 * 1024;
const MAX_LIST_ITEMS: usize = 100_000;
const MAX_LIST_COLLECTIONS: usize = 10_000;
const LOCK_VERSION_PREFIX: &str = "lock-sha256:";
const PROPFIND_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?><D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/></D:prop></D:propfind>"#;
const PROPFIND_MISSING_TARGET: &str = "PROPFIND 响应缺少目标资源自身条目";
const PROPFIND_NOT_COLLECTION: &str = "PROPFIND 响应中的目标资源不是集合";
const LOCK_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?><D:lockinfo xmlns:D="DAV:"><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype><D:owner><D:href>fullfold-sync</D:href></D:owner></D:lockinfo>"#;

/// WebDAV 目标目录检查结果（只读）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WebDavDirectoryState {
    /// 目录不存在。
    Missing,
    /// 目录存在且为空。
    Empty,
    /// 目录存在但不是空集合（或没有可用子项信息）。
    NonEmpty,
    /// 目标路径是文件而不是集合。
    File,
}

/// 校验 WebDAV 单层安全同步目录名：去首尾空白后非空、单层、不以 `.`/`..` 指代父级、
/// 不含 `/`、`\`、控制字符、查询/片段分隔符。返回规范化后的目录名。
pub fn validate_webdav_directory(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.is_empty() || name.len() > 128 {
        return Err(CoreError::Unsupported(
            "WebDAV 同步目录名长度必须为 1–128 字节".to_string(),
        ));
    }
    if name == "." || name == ".." {
        return Err(CoreError::Unsupported(
            "WebDAV 同步目录名不能是 `.` 或 `..`".to_string(),
        ));
    }
    if name.chars().any(|ch| {
        ch.is_control() || matches!(ch, '/' | '\\' | '?' | '#' | '%')
    }) {
        return Err(CoreError::Unsupported(
            "WebDAV 同步目录名只能是单层安全名称，不能包含斜杠、反斜杠、控制字符或 ? # %".to_string(),
        ));
    }
    if name.ends_with('.') {
        return Err(CoreError::Unsupported(
            "WebDAV 同步目录名不能以点号结尾".to_string(),
        ));
    }
    Ok(name.to_string())
}

/// 把 WebDAV 服务地址与单层同步目录拼成目标目录 URL（只做字符串/URL 校验，不发起网络请求）。
pub fn webdav_directory_endpoint(base: &str, directory: &str) -> Result<String> {
    let name = validate_webdav_directory(directory)?;
    let trimmed = base.trim();
    let mut base_url = Url::parse(trimmed)
        .map_err(|error| CoreError::Corrupt(format!("WebDAV 服务地址非法：{error}")))?;
    if !base_url.username().is_empty() || base_url.password().is_some() {
        return Err(CoreError::Corrupt(
            "WebDAV 地址不能包含账号或密码，请作为独立参数传入".to_string(),
        ));
    }
    if base_url.query().is_some() || base_url.fragment().is_some() {
        return Err(CoreError::Corrupt(
            "WebDAV 地址不能包含查询参数或片段".to_string(),
        ));
    }
    match base_url.scheme() {
        "https" => {}
        "http" if host_is_loopback(&base_url) => {}
        "http" => {
            return Err(CoreError::Unsupported(
                "WebDAV 默认要求 HTTPS；仅本机回环地址允许明文 HTTP 测试".to_string(),
            ));
        }
        _ => {
            return Err(CoreError::Unsupported(
                "WebDAV 地址只支持 http/https".to_string(),
            ));
        }
    }
    {
        let trailing_slashes = base_url.path().len()
            - base_url.path().trim_end_matches('/').len();
        let mut segments = base_url.path_segments_mut().map_err(|_| {
            CoreError::Corrupt("WebDAV 服务地址不能作为基础路径".to_string())
        })?;
        for _ in 0..trailing_slashes {
            segments.pop_if_empty();
        }
        segments.push(&name).push("");
    }
    // 与构造函数统一校验路径与编码，无需初始化 HTTP 客户端。
    let text = base_url.to_string();
    WebDavStorage::parse_location(&text)?;
    Ok(text)
}

/// 真实 WebDAV 存储：把 `<base_url>/<key>` 映射为 DAV 资源。
pub struct WebDavStorage {
    base_url: Url,
    base_url_text: String,
    base_path_decoded: String,
    authorization: Option<String>,
    secret: String,
    agent: ureq::Agent,
    max_retries: u32,
    probe_cancel: Option<Arc<AtomicBool>>,
    ensured_collections: Mutex<BTreeSet<String>>,
}

impl fmt::Debug for WebDavStorage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebDavStorage")
            .field("base_url", &self.redact(&self.base_url_text))
            .field(
                "auth",
                &if self.authorization.is_some() {
                    "<redacted>"
                } else {
                    "anonymous"
                },
            )
            .finish()
    }
}

#[derive(Debug, Clone)]
struct DavEntry {
    href: String,
    is_collection: bool,
}

struct DavResponse {
    status: u16,
    etag: Option<String>,
    lock_token: Option<String>,
    retry_after: Option<String>,
    body: Vec<u8>,
    /// 成功响应声明长度超过硬上限，未读取正文。
    body_overflow: bool,
    /// 无声明长度的成功响应恰好读满本次预算上限，由调用方校验长度/哈希边界。
    limit_reached: bool,
    /// 错误响应诊断正文是否完整读取。
    body_complete: bool,
    bytes_read: u64,
}

enum SendFailure {
    Transport { detail: String, bytes_read: u64 },
    Response(CoreError),
}

enum LockAcquisition {
    Acquired(String),
    Contended,
}

impl WebDavStorage {
    fn parse_location(base_url: &str) -> Result<(Url, String)> {
        let trimmed = base_url.trim();
        let mut url = Url::parse(trimmed)
            .map_err(|error| CoreError::Corrupt(format!("WebDAV 地址非法：{error}")))?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(CoreError::Corrupt(
                "WebDAV 地址不能包含账号或密码，请作为独立参数传入".to_string(),
            ));
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(CoreError::Corrupt(
                "WebDAV 地址不能包含查询参数或片段".to_string(),
            ));
        }
        match url.scheme() {
            "https" => {}
            "http" if host_is_loopback(&url) => {}
            "http" => {
                return Err(CoreError::Unsupported(
                    "WebDAV 默认要求 HTTPS；仅本机回环地址允许明文 HTTP 测试".to_string(),
                ));
            }
            _ => {
                return Err(CoreError::Unsupported(
                    "WebDAV 地址只支持 http/https".to_string(),
                ));
            }
        }
        if !url.path().ends_with('/') {
            let normalized = format!("{trimmed}/");
            url = Url::parse(&normalized)
                .map_err(|error| CoreError::Corrupt(format!("WebDAV 地址非法：{error}")))?;
        }
        let base_path_decoded = percent_decode(url.path())?;
        if base_path_decoded
            .split('/')
            .any(|segment| segment == "." || segment == "..")
        {
            return Err(CoreError::Corrupt("WebDAV 地址路径非法".to_string()));
        }
        Ok((url, base_path_decoded))
    }

    /// 创建 WebDAV 存储。`base_url` 必须是 HTTPS；仅 `localhost`/回环 IP 允许 HTTP。
    /// 凭据只保存在内存，不进入 URL、图库或日志。
    pub fn new(
        base_url: &str,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Result<Self> {
        let (url, base_path_decoded) = Self::parse_location(base_url)?;
        let username = username.into();
        let password = password.into();
        if username.contains(':')
            || username.chars().any(char::is_control)
            || password.chars().any(char::is_control)
        {
            return Err(CoreError::Corrupt(
                "WebDAV 账号或密码包含非法控制字符".to_string(),
            ));
        }
        let authorization = if username.is_empty() && password.is_empty() {
            None
        } else {
            Some(format!(
                "Basic {}",
                base64_encode(format!("{username}:{password}").as_bytes())
            ))
        };
        let base_url_text = url.as_str().to_string();
        Ok(Self {
            base_url: url,
            base_url_text,
            base_path_decoded,
            authorization,
            secret: password,
            agent: crate::net::agent_with_redirects(0),
            max_retries: DEFAULT_MAX_RETRIES,
            probe_cancel: None,
            ensured_collections: Mutex::new(BTreeSet::new()),
        })
    }

    pub(crate) fn for_probe(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.agent = if host_is_loopback(&self.base_url) {
            crate::net::direct_agent_with_timeouts(PROBE_HTTP_TIMEOUT, PROBE_HTTP_TIMEOUT, 0)
        } else {
            crate::net::agent_with_timeouts(PROBE_HTTP_TIMEOUT, PROBE_HTTP_TIMEOUT, 0)
        };
        self.max_retries = 0;
        self.probe_cancel = Some(cancel);
        self
    }

    fn propfind(&self, url: &str, depth: &str) -> Result<DavResponse> {
        self.request_retry(
            "PROPFIND",
            url,
            &[
                ("Depth".to_string(), depth.to_string()),
                ("Content-Type".to_string(), XML_CONTENT_TYPE.to_string()),
            ],
            Some(PROPFIND_BODY.as_bytes()),
            PROPFIND_MAX_BYTES,
        )
    }

    /// 只读连接测试：PROPFIND Depth:0 必须确认请求的目标本身是集合。
    pub fn test_connection(&self) -> Result<()> {
        let response = self.propfind(&self.base_url_text, "0")?;
        match response.status {
            200 | 207 => match self.base_collection_state(&response.body)? {
                WebDavDirectoryState::Empty | WebDavDirectoryState::NonEmpty => Ok(()),
                _ => Err(CoreError::Corrupt(PROPFIND_NOT_COLLECTION.to_string())),
            },
            404 => Err(CoreError::Io(std::io::Error::other(
                "WebDAV 远端目录不存在（404），连接测试不会自动创建目录".to_string(),
            ))),
            status => Err(self.status_error("连接测试", status)),
        }
    }

    /// 只读检查目标集合（当前 `base_url` 指向同步目录本身）：不创建目录、不写对象。
    pub(crate) fn inspect_base_collection(&self) -> Result<WebDavDirectoryState> {
        let response = self.propfind(&self.base_url_text, "1")?;
        match response.status {
            404 => Ok(WebDavDirectoryState::Missing),
            200 | 207 => self.base_collection_state(&response.body),
            status => Err(self.status_error("检查目录", status)),
        }
    }

    fn base_collection_state(&self, body: &[u8]) -> Result<WebDavDirectoryState> {
        let mut self_collection = None;
        let mut has_child = false;
        for entry in parse_multistatus(body)? {
            match self.href_to_relative_path(&self.base_url, &entry.href)? {
                None => self_collection = Some(entry.is_collection),
                Some(_) => has_child = true,
            }
        }
        match self_collection {
            None => Err(CoreError::Corrupt(PROPFIND_MISSING_TARGET.to_string())),
            Some(false) => Ok(WebDavDirectoryState::File),
            Some(true) if has_child => Ok(WebDavDirectoryState::NonEmpty),
            Some(true) => Ok(WebDavDirectoryState::Empty),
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

    /// 以当前集合为根构造一个只读子集合存储（共享同一凭据与取消令牌）。
    fn discovery_child(&self, directory: &str) -> Result<Self> {
        let endpoint = webdav_directory_endpoint(&self.base_url_text, directory)?;
        let (base_url, base_path_decoded) = Self::parse_location(&endpoint)?;
        let base_url_text = base_url.as_str().to_string();
        Ok(Self {
            base_url,
            base_url_text,
            base_path_decoded,
            authorization: self.authorization.clone(),
            secret: self.secret.clone(),
            agent: self.agent.clone(),
            max_retries: 0,
            probe_cancel: self.probe_cancel.clone(),
            ensured_collections: Mutex::new(BTreeSet::new()),
        })
    }

    fn root_library_name(&self) -> String {
        let path = percent_decode(self.base_url.path()).unwrap_or_default();
        path.trim_matches('/')
            .rsplit('/')
            .find(|segment| !segment.is_empty())
            .map(str::to_string)
            .or_else(|| {
                self.base_url
                    .host_str()
                    .filter(|host| !host.is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "/".to_string())
    }

    fn read_library_header_bounded(
        &self,
    ) -> Result<crate::sync::discovery::LibraryHeaderRead> {
        use crate::sync::discovery::LibraryHeaderRead;
        let attempt = self.get_bounded_with_usage(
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

    fn direct_child_listing(&self) -> Result<(Vec<String>, bool, bool)> {
        self.check_discovery_cancel()?;
        let request_url = Url::parse(&self.base_url_text)
            .map_err(|error| CoreError::Corrupt(format!("PROPFIND 请求地址非法：{error}")))?;
        let response = self.propfind(&self.base_url_text, "1")?;
        match response.status {
            200 | 207 => {}
            404 => {
                return Err(CoreError::NotFound(
                    "WebDAV 服务地址不存在（HTTP 404）".to_string(),
                ));
            }
            status => return Err(self.status_error("列举目录", status)),
        }
        let mut found_self = false;
        let mut collections = Vec::new();
        let mut truncated = false;
        let mut root_has_library = false;
        for entry in parse_multistatus(&response.body)? {
            match self.href_to_relative_path(&request_url, &entry.href)? {
                None => {
                    if !entry.is_collection {
                        return Err(CoreError::Corrupt(PROPFIND_NOT_COLLECTION.to_string()));
                    }
                    found_self = true;
                }
                Some(relative) => {
                    if relative.is_empty() {
                        continue;
                    }
                    if relative.contains('/') {
                        return Err(CoreError::Corrupt(
                            "PROPFIND 返回了超过一层的子项，已拒绝".to_string(),
                        ));
                    }
                    if entry.is_collection {
                        if validate_webdav_directory(&relative).is_err() {
                            continue;
                        }
                        if collections.len() >= crate::sync::discovery::MAX_DIRECT_LIBRARY_CHILDREN {
                            truncated = true;
                            continue;
                        }
                        if !collections.iter().any(|name| name == &relative) {
                            collections.push(relative);
                        }
                    } else if relative == "library.json" {
                        root_has_library = true;
                    }
                }
            }
        }
        if !found_self {
            return Err(CoreError::Corrupt(PROPFIND_MISSING_TARGET.to_string()));
        }
        collections.sort();
        Ok((collections, root_has_library, truncated))
    }

    /// 只读发现当前服务地址下一层的可用云端图库（不递归、不写入）。
    pub(crate) fn discover_libraries(&self) -> Result<CloudSyncLibraryList> {
        let started = std::time::Instant::now();
        let (collections, root_has_library, mut truncated) = self.direct_child_listing()?;
        let mut libraries = Vec::new();
        let mut push_valid = |location: String, name: String, id: String| {
            libraries.push(CloudSyncLibraryEntry {
                name,
                location,
                library_id: id,
            });
        };
        if root_has_library {
            match self.read_library_header_bounded() {
                Ok(crate::sync::discovery::LibraryHeaderRead::Valid(id)) => {
                    push_valid(String::new(), self.root_library_name(), id);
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
        for directory in collections {
            self.check_discovery_cancel()?;
            if started.elapsed() >= crate::sync::discovery::MAX_LIBRARY_DISCOVERY_DURATION {
                truncated = true;
                break;
            }
            let child = self.discovery_child(&directory)?;
            match child.read_library_header_bounded() {
                Ok(crate::sync::discovery::LibraryHeaderRead::Valid(id)) => {
                    let name = directory.clone();
                    push_valid(directory, name, id);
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

    /// 仅在确认新建后创建当前目标集合（单层同步目录）；已存在（405）返回 `Ok(false)`。
    /// 不删除目录，不覆盖同名文件；父目录缺失（409）明确报错。
    pub(crate) fn create_base_collection(&self) -> Result<bool> {
        let response = self.request_retry(
            "MKCOL",
            &self.base_url_text,
            &[],
            None,
            ERROR_BODY_MAX_BYTES,
        )?;
        match response.status {
            200 | 201 | 204 => Ok(true),
            405 => Ok(false),
            409 => Err(CoreError::Io(std::io::Error::other(
                "WebDAV 创建目录失败：父目录不存在（HTTP 409），请检查服务地址或同步目录".to_string(),
            ))),
            status => Err(self.status_error("创建目录", status)),
        }
    }

    fn object_url(&self, key: &str) -> String {
        format!("{}{}", self.base_url_text, key)
    }

    fn collection_url(&self, collection: &str) -> String {
        if collection.is_empty() {
            self.base_url_text.clone()
        } else {
            format!("{}{}/", self.base_url_text, collection)
        }
    }

    fn redact(&self, text: &str) -> String {
        let secrets: Vec<String> = if self.secret.is_empty() {
            Vec::new()
        } else {
            vec![self.secret.clone()]
        };
        redact_text(text, &secrets)
    }

    fn transport_error(&self, action: &str, detail: &str) -> CoreError {
        CoreError::Io(std::io::Error::other(format!(
            "WebDAV {action}网络失败：{}",
            self.redact(detail)
        )))
    }

    fn status_error(&self, action: &str, status: u16) -> CoreError {
        let message = match status {
            401 => format!("WebDAV {action}认证失败（HTTP 401）"),
            403 => format!("WebDAV {action}权限不足（HTTP 403）"),
            404 => format!("WebDAV {action}资源不存在（HTTP 404）"),
            405 => format!("WebDAV {action}不被服务器允许（HTTP 405）"),
            409 => format!("WebDAV {action}父目录缺失或状态冲突（HTTP 409）"),
            412 => format!("WebDAV {action}前置条件未满足（HTTP 412）"),
            423 => format!("WebDAV {action}目标被锁定（HTTP 423）"),
            507 => format!("WebDAV {action}远端存储空间不足（HTTP 507）"),
            300..=399 => format!(
                "WebDAV {action}收到重定向（HTTP {status}），已拒绝自动跟随以避免跨源泄露凭据"
            ),
            _ => format!("WebDAV {action}失败（HTTP {status}）"),
        };
        if matches!(status, 401 | 403) {
            return CoreError::cloud_sync_request(
                message,
                std::io::ErrorKind::PermissionDenied,
                status == 401,
                None,
            );
        }
        CoreError::Io(std::io::Error::other(message))
    }

    fn send_once(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        max_body: usize,
        error_body_limit: usize,
    ) -> std::result::Result<DavResponse, SendFailure> {
        let mut request = self.agent.request(method, url);
        if let Some(cancel) = &self.probe_cancel {
            if cancel.load(Ordering::SeqCst) {
                return Err(SendFailure::Response(CoreError::Canceled));
            }
            request = request.timeout(PROBE_HTTP_TIMEOUT);
        }
        if let Some(authorization) = &self.authorization {
            request = request.set("Authorization", authorization);
        }
        for (name, value) in headers {
            request = request.set(name, value);
        }
        let result = match body {
            Some(bytes) => request.send_bytes(bytes),
            None => request.call(),
        };
        let response = match result {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(ureq::Error::Transport(error)) => {
                return Err(SendFailure::Transport {
                    detail: error.to_string(),
                    bytes_read: 0,
                });
            }
        };
        let status = response.status();
        let etag = response
            .header("ETag")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let lock_token = response.header("Lock-Token").map(str::to_string);
        let retry_after = response.header("Retry-After").map(str::to_string);
        let content_length = response
            .header("Content-Length")
            .and_then(|value| value.trim().parse::<usize>().ok());
        let mut reader = response.into_reader();
        let mut body = Vec::new();
        let mut body_overflow = false;
        let mut limit_reached = false;
        let mut body_complete = method == "HEAD";
        let mut bytes_read = 0u64;
        if method != "HEAD" {
            if (200..300).contains(&status) {
                let read = read_bounded_http_body(
                    &mut reader,
                    max_body as u64,
                    content_length.map(|length| length as u64),
                );
                bytes_read = read.bytes_read;
                if let Some(error) = read.io_error {
                    return Err(SendFailure::Transport {
                        detail: error.to_string(),
                        bytes_read,
                    });
                }
                if content_length.is_some() && !read.body_complete && !read.declared_overflow {
                    return Err(SendFailure::Transport {
                        detail: "读取响应失败".to_string(),
                        bytes_read,
                    });
                }
                body = read.body;
                body_overflow = read.declared_overflow;
                limit_reached = read.limit_reached;
                body_complete = read.body_complete;
            } else {
                // 错误响应按共享剩余字节与固定诊断上限读取前缀；余额不足时
                // 不截断分类，调用方拿到 Deferred 后延期重试。
                let read = read_prefix(&mut reader, error_body_limit as u64);
                bytes_read = read.bytes_read;
                if let Some(error) = read.io_error {
                    return Err(SendFailure::Transport {
                        detail: error.to_string(),
                        bytes_read,
                    });
                }
                body_complete = match content_length {
                    Some(length) => bytes_read as usize == length,
                    None => read.eof,
                };
                body = read.body;
            }
        }
        Ok(DavResponse {
            status,
            etag,
            lock_token,
            retry_after,
            body,
            body_overflow,
            limit_reached,
            body_complete,
            bytes_read,
        })
    }

    fn retry_delay(&self, attempt: u32) -> Duration {
        let shift = attempt.min(8);
        RETRY_BASE_DELAY
            .saturating_mul(1u32 << shift)
            .min(MAX_RETRY_DELAY)
    }

    fn request_raw(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        max_body: usize,
    ) -> Result<DavResponse> {
        let mut last_transport = None;
        for attempt in 0..=self.max_retries {
            match self.send_once(method, url, headers, body, max_body, ERROR_BODY_MAX_BYTES) {
                Ok(response) => {
                    if is_retryable_status(response.status) {
                        let hint = response.retry_after.as_deref().and_then(parse_retry_after);
                        if attempt < self.max_retries && hint.is_none_or(|delay| delay <= MAX_RETRY_AFTER) {
                            thread::sleep(hint.unwrap_or_else(|| self.retry_delay(attempt)));
                            continue;
                        }
                        if response.status == 429 || hint.is_some() {
                            return Err(rate_limit_error(response.status, hint));
                        }
                    }
                    return Ok(response);
                }
                Err(SendFailure::Response(error)) => return Err(error),
                Err(SendFailure::Transport { detail, .. }) => {
                    last_transport = Some(detail);
                    if attempt < self.max_retries {
                        thread::sleep(self.retry_delay(attempt));
                    }
                }
            }
        }
        Err(self.transport_error(method, last_transport.as_deref().unwrap_or("未知网络错误")))
    }

    fn request_retry(
        &self,
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        max_body: usize,
    ) -> Result<DavResponse> {
        let response = self.request_raw(method, url, headers, body, max_body)?;
        if response.body_overflow || response.limit_reached {
            return Err(CoreError::Corrupt(format!(
                "WebDAV 响应超过大小上限（{max_body} 字节），已拒绝截断读取"
            )));
        }
        Ok(response)
    }

    fn get_bounded_accounted_impl(&self, key: &str, max_bytes: u64) -> Result<BoundedRead> {
        let attempt = self.get_bounded_with_usage_impl(key, max_bytes);
        match attempt.outcome {
            Ok(object) => Ok(BoundedRead {
                object,
                bytes_read: attempt.bytes_read,
            }),
            Err(error) => Err(error),
        }
    }

    fn get_bounded_with_usage_impl(&self, key: &str, max_bytes: u64) -> BoundedAttempt {
        if let Err(error) = validate_key(key) {
            return BoundedAttempt {
                outcome: Err(error),
                bytes_read: 0,
            };
        }
        let cap = if self.probe_cancel.is_some() {
            PROBE_OBJECT_BYTES as u64
        } else {
            OBJECT_MAX_BYTES as u64
        };
        let total_limit = max_bytes.min(cap);
        let url = self.object_url(key);
        let mut attempt = 0u32;
        let mut consumed = 0u64;
        loop {
            if self
                .probe_cancel
                .as_ref()
                .is_some_and(|cancel| cancel.load(Ordering::SeqCst))
            {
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
            let max_body = usize::try_from(remaining).unwrap_or(usize::MAX);
            let error_limit = usize::try_from(remaining.min(ERROR_BODY_MAX_BYTES as u64))
                .unwrap_or(ERROR_BODY_MAX_BYTES);
            let prior = consumed;
            match self.send_once("GET", &url, &[], None, max_body, error_limit) {
                Err(SendFailure::Transport { detail, bytes_read }) => {
                    consumed = consumed.saturating_add(bytes_read).min(total_limit);
                    let remaining_after = total_limit.saturating_sub(consumed);
                    if attempt < self.max_retries && remaining_after > 0 {
                        thread::sleep(self.retry_delay(attempt));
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
                        outcome: Err(self.transport_error("读取", &detail)),
                        bytes_read: consumed,
                    };
                }
                Err(SendFailure::Response(error)) => {
                    return BoundedAttempt {
                        outcome: Err(error),
                        bytes_read: consumed,
                    };
                }
                Ok(response) => {
                    consumed = consumed.saturating_add(response.bytes_read).min(total_limit);
                    let remaining_after = total_limit.saturating_sub(consumed);
                    if is_retryable_status(response.status) {
                        let hint = response.retry_after.as_deref().and_then(parse_retry_after);
                        if attempt < self.max_retries
                            && hint.is_none_or(|delay| delay <= MAX_RETRY_AFTER)
                        {
                            if remaining_after == 0 && consumed > 0 {
                                return BoundedAttempt {
                                    outcome: Ok(BoundedObject::Deferred { bytes_read: consumed }),
                                    bytes_read: consumed,
                                };
                            }
                            thread::sleep(hint.unwrap_or_else(|| self.retry_delay(attempt)));
                            attempt += 1;
                            continue;
                        }
                        if response.status == 429 || hint.is_some() {
                            return BoundedAttempt {
                                outcome: Err(rate_limit_error(response.status, hint)),
                                bytes_read: consumed,
                            };
                        }
                    }
                    if response.status == 401 {
                        return BoundedAttempt {
                            outcome: Err(self.status_error("读取", 401)),
                            bytes_read: consumed,
                        };
                    }
                    if response.status == 404 {
                        if !response.body_complete && error_limit < ERROR_BODY_MAX_BYTES {
                            return BoundedAttempt {
                                outcome: Ok(BoundedObject::Deferred { bytes_read: consumed }),
                                bytes_read: consumed,
                            };
                        }
                        return BoundedAttempt {
                            outcome: Ok(BoundedObject::Missing),
                            bytes_read: consumed,
                        };
                    }
                    if response.status == 200 {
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
                    if !response.body_complete && error_limit < ERROR_BODY_MAX_BYTES {
                        return BoundedAttempt {
                            outcome: Ok(BoundedObject::Deferred { bytes_read: consumed }),
                            bytes_read: consumed,
                        };
                    }
                    return BoundedAttempt {
                        outcome: Err(self.status_error("读取", response.status)),
                        bytes_read: consumed,
                    };
                }
            }
        }
    }

    fn href_to_relative_path(&self, request_url: &Url, href: &str) -> Result<Option<String>> {
        let href = href.trim_matches(' ');
        // URL 解析会折叠点段、移除控制字符并把反斜杠当成分隔符，须先检查原始引用。
        let reference = percent_decode(href)?;
        if href.is_empty()
            || reference.chars().any(|ch| ch.is_control() || ch == '\\')
            || reference
                .split('/')
                .any(|segment| matches!(segment, "." | ".."))
            || href
                .as_bytes()
                .windows(3)
                .any(|escape| escape.eq_ignore_ascii_case(b"%2f"))
        {
            return Err(CoreError::Corrupt("PROPFIND href 路径非法".to_string()));
        }
        let resolved = request_url
            .join(href)
            .map_err(|error| CoreError::Corrupt(format!("PROPFIND href 非法：{error}")))?;
        if resolved.origin() != self.base_url.origin() {
            return Err(CoreError::Corrupt(
                "PROPFIND 返回跨源 href，已拒绝".to_string(),
            ));
        }
        if resolved.query().is_some()
            || resolved.fragment().is_some()
            || !resolved.username().is_empty()
            || resolved.password().is_some()
        {
            return Err(CoreError::Corrupt(
                "PROPFIND href 含查询、片段或凭据".to_string(),
            ));
        }
        let decoded = percent_decode(resolved.path())?;
        if decoded.trim_end_matches('/') == self.base_path_decoded.trim_end_matches('/') {
            return Ok(None);
        }
        // 基础路径含尾斜杠，确保只有真正的子项能通过前缀检查。
        let Some(relative) = decoded.strip_prefix(&self.base_path_decoded) else {
            return Err(CoreError::Corrupt(
                "PROPFIND 返回越界 href，已拒绝".to_string(),
            ));
        };
        Ok(Some(relative.trim_end_matches('/').to_string()))
    }

    fn list_recursive(&self, prefix: &str) -> Result<Vec<String>> {
        validate_prefix(prefix)?;
        let start_collection = prefix_collection(prefix);
        if !start_collection.is_empty() {
            validate_key(&start_collection)?;
        }
        let mut results = BTreeSet::new();
        let mut visited = BTreeSet::new();
        let mut queue = VecDeque::new();
        queue.push_back(start_collection.to_string());
        while let Some(collection) = queue.pop_front() {
            if !visited.insert(collection.clone()) {
                continue;
            }
            if visited.len() > MAX_LIST_COLLECTIONS {
                return Err(CoreError::Corrupt(
                    "WebDAV 目录层级超过上限，已拒绝静默截断".to_string(),
                ));
            }
            let url = self.collection_url(&collection);
            let response = self.propfind(&url, "1")?;
            match response.status {
                404 => continue,
                207 | 200 => {}
                status => return Err(self.status_error("列举", status)),
            }
            let request_url = Url::parse(&url)
                .map_err(|error| CoreError::Corrupt(format!("PROPFIND 请求地址非法：{error}")))?;
            let mut found_collection = false;
            for entry in parse_multistatus(&response.body)? {
                let key = self
                    .href_to_relative_path(&request_url, &entry.href)?
                    .unwrap_or_default();
                if key == collection {
                    if !entry.is_collection {
                        return Err(CoreError::Corrupt(PROPFIND_NOT_COLLECTION.to_string()));
                    }
                    found_collection = true;
                    continue;
                }
                if key.is_empty() {
                    continue;
                }
                validate_key(&key)?;
                if entry.is_collection {
                    if !visited.contains(&key) {
                        queue.push_back(key);
                    }
                } else {
                    if results.len() >= MAX_LIST_ITEMS {
                        return Err(CoreError::Corrupt(
                            "WebDAV 列举结果超过安全上限，已拒绝静默截断".to_string(),
                        ));
                    }
                    results.insert(key);
                }
            }
            if !found_collection {
                return Err(CoreError::Corrupt(PROPFIND_MISSING_TARGET.to_string()));
            }
        }
        Ok(results
            .into_iter()
            .filter(|key| key.starts_with(prefix))
            .collect())
    }

    fn ensure_parents(&self, key: &str) -> Result<()> {
        let Some((parent, _)) = key.rsplit_once('/') else {
            return Ok(());
        };
        let mut built = String::new();
        for segment in parent.split('/') {
            if !built.is_empty() {
                built.push('/');
            }
            built.push_str(segment);
            let already = self
                .ensured_collections
                .lock()
                .map(|set| set.contains(&built))
                .unwrap_or(false);
            if already {
                continue;
            }
            let url = self.collection_url(&built);
            let response = self.request_retry("MKCOL", &url, &[], None, ERROR_BODY_MAX_BYTES)?;
            match response.status {
                200 | 201 | 204 | 405 => {
                    if let Ok(mut set) = self.ensured_collections.lock() {
                        set.insert(built.clone());
                    }
                }
                status => return Err(self.status_error("创建目录", status)),
            }
        }
        Ok(())
    }

    fn forget_parents(&self, key: &str) {
        if let Some((parent, _)) = key.rsplit_once('/')
            && let Ok(mut set) = self.ensured_collections.lock()
        {
            for segment_count in 1..=parent.split('/').count() {
                let prefix: String = parent
                    .split('/')
                    .take(segment_count)
                    .collect::<Vec<_>>()
                    .join("/");
                set.remove(&prefix);
            }
        }
    }

    fn lock_version(bytes: &[u8]) -> String {
        format!("{LOCK_VERSION_PREFIX}{}", sha256_hex(bytes))
    }

    fn version_for_etag(etag: Option<&str>, bytes: &[u8]) -> Option<String> {
        match etag {
            Some(value) if is_strong_etag(value) => Some(value.to_string()),
            _ => Some(Self::lock_version(bytes)),
        }
    }

    fn acquire_lock(&self, key: &str) -> Result<LockAcquisition> {
        let url = self.object_url(key);
        let headers = vec![
            ("Depth".to_string(), "0".to_string()),
            ("Timeout".to_string(), "Second-30".to_string()),
            ("Content-Type".to_string(), XML_CONTENT_TYPE.to_string()),
        ];
        let response = self.request_retry(
            "LOCK",
            &url,
            &headers,
            Some(LOCK_BODY.as_bytes()),
            PROPFIND_MAX_BYTES,
        )?;
        match response.status {
            200 | 201 => {}
            423 => return Ok(LockAcquisition::Contended),
            405 | 501 => {
                return Err(CoreError::Unsupported(
                    "WebDAV 服务器不支持写锁且未提供强 ETag，无法安全执行条件发布".to_string(),
                ));
            }
            status => return Err(self.status_error("获取写锁", status)),
        }
        let token = response
            .lock_token
            .as_deref()
            .and_then(normalize_lock_token)
            .or_else(|| parse_lock_token_from_body(&response.body))
            .ok_or_else(|| {
                CoreError::Corrupt("WebDAV 写锁响应缺少 Lock-Token，无法安全条件写".to_string())
            })?;
        Ok(LockAcquisition::Acquired(token))
    }

    fn release_lock(&self, key: &str, token: &str) -> Result<()> {
        let url = self.object_url(key);
        let headers = vec![("Lock-Token".to_string(), format!("<{token}>"))];
        let response = self.request_retry("UNLOCK", &url, &headers, None, ERROR_BODY_MAX_BYTES)?;
        match response.status {
            200 | 204 => Ok(()),
            status => Err(self.status_error("释放写锁", status)),
        }
    }

    fn put_if_version_under_lock(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: &str,
    ) -> Result<ConditionalPut> {
        let token = match self.acquire_lock(key)? {
            LockAcquisition::Acquired(token) => token,
            LockAcquisition::Contended => return Ok(ConditionalPut::Conflict),
        };
        let outcome = (|| -> Result<ConditionalPut> {
            let current = self.get_with_version(key)?;
            let Some(current) = current else {
                return Ok(ConditionalPut::Conflict);
            };
            if current.version != expected_version {
                return Ok(ConditionalPut::Conflict);
            }
            let headers = vec![
                ("If".to_string(), format!("(<{token}>)")),
                (
                    "Content-Type".to_string(),
                    "application/octet-stream".to_string(),
                ),
            ];
            let response = self.request_retry(
                "PUT",
                &self.object_url(key),
                &headers,
                Some(bytes),
                ERROR_BODY_MAX_BYTES,
            )?;
            match response.status {
                200 | 201 | 204 => Ok(ConditionalPut::Written {
                    version: match response.etag.as_deref() {
                        Some(etag) => Self::version_for_etag(Some(etag), bytes)
                            .unwrap_or_else(|| Self::lock_version(bytes)),
                        None => Self::lock_version(bytes),
                    },
                }),
                412 => Ok(ConditionalPut::Conflict),
                status => Err(self.status_error("条件写入", status)),
            }
        })();
        let released = self.release_lock(key, &token);
        match outcome {
            Ok(value) => {
                released?;
                Ok(value)
            }
            Err(error) => {
                let _ = released;
                Err(error)
            }
        }
    }

    fn verify_ambiguous_write(&self, key: &str, bytes: &[u8]) -> Result<Option<ConditionalPut>> {
        let Some(current) = self.get_with_version(key)? else {
            return Ok(None);
        };
        if current.bytes == bytes {
            Ok(Some(ConditionalPut::Written {
                version: current.version,
            }))
        } else {
            Ok(Some(ConditionalPut::Conflict))
        }
    }
}

const XML_CONTENT_TYPE: &str = "application/xml; charset=utf-8";

impl SyncStorage for WebDavStorage {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        validate_key(key)?;
        let url = self.object_url(key);
        let limit = if self.probe_cancel.is_some() { PROBE_OBJECT_BYTES } else { OBJECT_MAX_BYTES };
        let response = self.request_retry("GET", &url, &[], None, limit)?;
        match response.status {
            200 => Ok(Some(response.body)),
            404 => Ok(None),
            status => Err(self.status_error("读取", status)),
        }
    }

    fn get_bounded(&self, key: &str, max_bytes: u64) -> Result<BoundedObject> {
        self.get_bounded_with_usage_impl(key, max_bytes).outcome
    }

    fn get_bounded_accounted(&self, key: &str, max_bytes: u64) -> Result<BoundedRead> {
        self.get_bounded_accounted_impl(key, max_bytes)
    }

    fn get_bounded_with_usage(&self, key: &str, max_bytes: u64) -> BoundedAttempt {
        self.get_bounded_with_usage_impl(key, max_bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        validate_key(key)?;
        self.ensure_parents(key)?;
        let headers = vec![(
            "Content-Type".to_string(),
            "application/octet-stream".to_string(),
        )];
        let mut response = self.request_retry(
            "PUT",
            &self.object_url(key),
            &headers,
            Some(bytes),
            ERROR_BODY_MAX_BYTES,
        )?;
        if response.status == 409 {
            self.forget_parents(key);
            self.ensure_parents(key)?;
            response = self.request_retry(
                "PUT",
                &self.object_url(key),
                &headers,
                Some(bytes),
                ERROR_BODY_MAX_BYTES,
            )?;
        }
        match response.status {
            200 | 201 | 204 => Ok(()),
            status => Err(self.status_error("写入", status)),
        }
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        self.list_recursive(prefix)
    }

    fn get_with_version(&self, key: &str) -> Result<Option<VersionedBytes>> {
        validate_key(key)?;
        let url = self.object_url(key);
        let response = self.request_retry("GET", &url, &[], None, OBJECT_MAX_BYTES)?;
        match response.status {
            200 => {
                let version = Self::version_for_etag(response.etag.as_deref(), &response.body)
                    .ok_or_else(|| CoreError::Corrupt("WebDAV 对象缺少可用版本信息".to_string()))?;
                Ok(Some(VersionedBytes {
                    bytes: response.body,
                    version,
                }))
            }
            404 => Ok(None),
            status => Err(self.status_error("读取", status)),
        }
    }

    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> Result<ConditionalPut> {
        validate_key(key)?;
        if let Some(expected) = expected_version {
            if let Some(_hash) = expected.strip_prefix(LOCK_VERSION_PREFIX) {
                return self.put_if_version_under_lock(key, bytes, expected);
            }
            if !is_strong_etag(expected) {
                return Err(CoreError::Unsupported(
                    "WebDAV 条件写入只接受强 ETag 或加锁校验版本，已拒绝伪条件写".to_string(),
                ));
            }
        }
        self.ensure_parents(key)?;
        let headers = if let Some(expected) = expected_version {
            vec![
                ("If-Match".to_string(), expected.to_string()),
                (
                    "Content-Type".to_string(),
                    "application/octet-stream".to_string(),
                ),
            ]
        } else {
            vec![
                ("If-None-Match".to_string(), "*".to_string()),
                (
                    "Content-Type".to_string(),
                    "application/octet-stream".to_string(),
                ),
            ]
        };
        let url = self.object_url(key);
        let mut ambiguous = false;
        let mut ambiguous_transport = None;
        for attempt in 0..=self.max_retries {
            let response = match self.send_once(
                "PUT",
                &url,
                &headers,
                Some(bytes),
                ERROR_BODY_MAX_BYTES,
                ERROR_BODY_MAX_BYTES,
            ) {
                    Ok(response) => response,
                    Err(SendFailure::Response(error)) => return Err(error),
                    Err(SendFailure::Transport { detail, .. }) => {
                        ambiguous = true;
                        ambiguous_transport = Some(detail);
                        if attempt < self.max_retries {
                            thread::sleep(self.retry_delay(attempt));
                            continue;
                        }
                        if let Some(result) = self.verify_ambiguous_write(key, bytes)? {
                            return Ok(result);
                        }
                        return Err(self.transport_error(
                            "条件写入",
                            ambiguous_transport.as_deref().unwrap_or("未知网络错误"),
                        ));
                    }
                };
            if response.status == 412 {
                if ambiguous && let Some(result) = self.verify_ambiguous_write(key, bytes)? {
                    return Ok(result);
                }
                return Ok(ConditionalPut::Conflict);
            }
            if matches!(response.status, 200 | 201 | 204) {
                if let Some(etag) = response.etag.as_deref().filter(|etag| is_strong_etag(etag)) {
                    return Ok(ConditionalPut::Written {
                        version: etag.to_string(),
                    });
                }
                let Some(current) = self.get_with_version(key)? else {
                    return Ok(ConditionalPut::Conflict);
                };
                if current.bytes != bytes {
                    return Ok(ConditionalPut::Conflict);
                }
                return Ok(ConditionalPut::Written {
                    version: current.version,
                });
            }
            if (200..300).contains(&response.status) {
                return Err(CoreError::Io(std::io::Error::other(format!(
                    "WebDAV 条件写入返回非最终状态（HTTP {}），无法确认已提交",
                    response.status
                ))));
            }
            if is_retryable_status(response.status) {
                let hint = response.retry_after.as_deref().and_then(parse_retry_after);
                if attempt < self.max_retries && hint.is_none_or(|delay| delay <= MAX_RETRY_AFTER) {
                    thread::sleep(hint.unwrap_or_else(|| self.retry_delay(attempt)));
                    continue;
                }
                if response.status == 429 || hint.is_some() {
                    return Err(rate_limit_error(response.status, hint));
                }
            }
            return Err(self.status_error("条件写入", response.status));
        }
        Err(self.transport_error(
            "条件写入",
            ambiguous_transport.as_deref().unwrap_or("重试次数耗尽"),
        ))
    }
}

fn host_is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

fn rate_limit_error(status: u16, retry_after: Option<Duration>) -> CoreError {
    CoreError::cloud_sync_request(
        format!("WebDAV 请求被限流或服务暂不可用（HTTP {status}）"),
        std::io::ErrorKind::WouldBlock,
        false,
        retry_after,
    )
}

fn is_retryable_status(status: u16) -> bool {
    matches!(status, 408 | 425 | 429 | 500 | 502 | 503 | 504)
}

fn is_strong_etag(value: &str) -> bool {
    let value = value.trim();
    value.len() >= 2
        && value.starts_with('"')
        && value.ends_with('"')
        && !value.chars().any(|ch| ch.is_control())
}

fn validate_prefix(prefix: &str) -> Result<()> {
    if prefix.is_empty() {
        return Ok(());
    }
    let trimmed = prefix.strip_suffix('/').unwrap_or(prefix);
    validate_key(trimmed)?;
    if prefix.ends_with("//") {
        return Err(CoreError::Corrupt(format!("WebDAV 前缀非法：{prefix}")));
    }
    Ok(())
}

fn prefix_collection(prefix: &str) -> &str {
    if prefix.is_empty() {
        return "";
    }
    if prefix.ends_with('/') {
        return prefix.trim_end_matches('/');
    }
    prefix.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("")
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex_lower(&Sha256::digest(bytes))
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 63) as usize] as char);
        out.push(TABLE[((triple >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn percent_decode(input: &str) -> Result<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(CoreError::Corrupt("WebDAV 路径转义非法".to_string()));
            }
            let high = hex_value(bytes[index + 1])
                .ok_or_else(|| CoreError::Corrupt("WebDAV 路径转义非法".to_string()))?;
            let low = hex_value(bytes[index + 2])
                .ok_or_else(|| CoreError::Corrupt("WebDAV 路径转义非法".to_string()))?;
            out.push((high << 4) | low);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).map_err(|_| CoreError::Corrupt("WebDAV 路径转义不是 UTF-8".to_string()))
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn parse_lock_token_from_body(xml: &[u8]) -> Option<String> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut in_locktoken = false;
    let mut in_href = false;
    let mut token = String::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(element)) => {
                let name = element.local_name();
                match name.as_ref() {
                    b"locktoken" => in_locktoken = true,
                    b"href" if in_locktoken => in_href = true,
                    _ => {}
                }
            }
            Ok(Event::End(element)) => {
                let name = element.local_name();
                match name.as_ref() {
                    b"href" => in_href = false,
                    b"locktoken" => in_locktoken = false,
                    _ => {}
                }
            }
            Ok(Event::Text(text)) if in_href => {
                if let Ok(decoded) = text.unescape() {
                    token.push_str(&decoded);
                }
            }
            Ok(Event::CData(cdata)) if in_href => {
                token.push_str(&String::from_utf8_lossy(&cdata.into_inner()));
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
        buf.clear();
    }
    normalize_lock_token(&token)
}

fn normalize_lock_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let token = trimmed
        .strip_prefix('<')
        .and_then(|value| value.strip_suffix('>'))
        .unwrap_or(trimmed)
        .trim();
    if token.is_empty()
        || token
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        None
    } else {
        Some(token.to_string())
    }
}

fn parse_multistatus(xml: &[u8]) -> Result<Vec<DavEntry>> {
    let mut reader = NsReader::from_reader(xml);
    reader.config_mut().expand_empty_elements = true;
    let dav_namespace = ResolveResult::Bound(Namespace(b"DAV:"));
    let missing_href = || CoreError::Corrupt("WebDAV 多状态响应的 href 缺失或为空".to_string());
    let mut entries = Vec::new();
    let mut href: Option<String> = None;
    let mut in_href = false;
    let mut in_status = false;
    let mut propstat_status: Option<String> = None;
    let mut propstat_type = None;
    let mut confirmed_type = None;
    let mut depth = 0;
    let mut collection_path_depth = 0;
    let mut closed_root = false;
    loop {
        let text_target = match depth {
            3 if in_href => href.as_mut(),
            4 if in_status => propstat_status.as_mut(),
            _ => None,
        };
        match reader.read_resolved_event() {
            Ok((namespace, Event::Start(element))) => {
                depth += 1;
                if in_status {
                    in_status = false;
                    propstat_status = Some(String::new());
                }
                if namespace != dav_namespace {
                    continue;
                }
                match (element.local_name().as_ref(), depth, href.as_ref()) {
                    (b"multistatus", 1, _) => collection_path_depth = depth,
                    (b"response", 2, None) if collection_path_depth == 1 => {
                        href = Some(String::new());
                        collection_path_depth = depth;
                    }
                    (b"response", _, _) => {
                        return Err(CoreError::Corrupt(
                            "WebDAV 多状态响应结构非法".to_string(),
                        ));
                    }
                    // 资源地址是 response 的直接子节点，location/href 等嵌套地址不能代替它。
                    (b"href", 3, Some(href)) if href.is_empty() => in_href = true,
                    (b"href", 3, Some(_)) => {
                        return Err(CoreError::Corrupt(
                            "WebDAV 多状态响应包含多个资源 href".to_string(),
                        ));
                    }
                    // 只沿当前响应的 propstat/prop/resourcetype 父链识别集合。
                    (b"propstat", 3, _) if collection_path_depth == 2 => {
                        propstat_status = None;
                        propstat_type = None;
                        collection_path_depth = depth;
                    }
                    (b"prop", 4, _) if collection_path_depth == 3 => collection_path_depth = depth,
                    (b"resourcetype", 5, _) if collection_path_depth == 4 => {
                        if propstat_type.is_some() {
                            return Err(CoreError::Corrupt("DAV:propstat 含重复的资源类型".into()));
                        }
                        propstat_type = Some(false);
                        collection_path_depth = depth;
                    }
                    (b"collection", 6, _) if collection_path_depth == 5 => {
                        propstat_type = Some(true);
                    }
                    (b"status", 4, _) if collection_path_depth == 3 => {
                        if propstat_status.is_some() {
                            return Err(CoreError::Corrupt("DAV:propstat 含重复的状态".into()));
                        }
                        propstat_status = Some(String::new());
                        in_status = true;
                    }
                    _ => {}
                }
            }
            Ok((_, Event::Text(text))) => {
                if let Some(target) = text_target {
                    let decoded = text.unescape().map_err(|error| {
                        CoreError::Corrupt(format!("WebDAV 多状态文本非法：{error}"))
                    })?;
                    target.push_str(&decoded);
                }
            }
            Ok((_, Event::CData(cdata))) => {
                if let Some(target) = text_target {
                    let decoded = std::str::from_utf8(&cdata).map_err(|error| {
                        CoreError::Corrupt(format!("WebDAV 多状态文本非法：{error}"))
                    })?;
                    target.push_str(decoded);
                }
            }
            Ok((namespace, Event::End(element))) => {
                let name = element.local_name();
                match (namespace == dav_namespace, name.as_ref()) {
                    (true, b"href") if in_href && depth == 3 => {
                        in_href = false;
                        if href.as_ref().is_some_and(|href| href.trim().is_empty()) {
                            return Err(missing_href());
                        }
                    }
                    (true, b"status") if depth == 4 => in_status = false,
                    (true, b"propstat") if depth == 3 && collection_path_depth == 3 => {
                        if let Some(is_collection) = propstat_type
                            && matches!(
                                propstat_status.as_deref().and_then(parse_propstat_status),
                                Some(200..=299)
                            )
                        {
                            if confirmed_type.is_some_and(|previous| previous != is_collection) {
                                return Err(CoreError::Corrupt("PROPFIND 响应含冲突的资源类型".into()));
                            }
                            confirmed_type = Some(is_collection);
                        }
                    }
                    (true, b"response") => {
                        let href = href
                            .take()
                            .filter(|href| !href.is_empty())
                            .ok_or_else(&missing_href)?;
                        let is_collection = confirmed_type.take().ok_or_else(|| {
                            CoreError::Corrupt(
                                "PROPFIND 响应的资源类型未确认：缺少状态为 2xx 的 DAV:resourcetype".into(),
                            )
                        })?;
                        entries.push(DavEntry { href, is_collection });
                    }
                    (true, b"multistatus") if depth == 1 => closed_root = true,
                    _ => {}
                }
                depth -= 1;
                collection_path_depth = collection_path_depth.min(depth);
            }
            Ok((_, Event::Eof)) => break,
            Err(error) => {
                return Err(CoreError::Corrupt(format!(
                    "WebDAV 多状态 XML 损坏：{error}"
                )));
            }
            _ => {}
        }
    }
    if !closed_root {
        return Err(CoreError::Corrupt(
            "WebDAV 多状态响应不完整或被截断".to_string(),
        ));
    }
    Ok(entries)
}

fn parse_propstat_status(status: &str) -> Option<u16> {
    let (version, rest) = status.strip_prefix("HTTP/")?.split_once(' ')?;
    // RFC 9112 要求状态码后的 SP，即使省略 reason-phrase。
    let (code, reason) = rest.split_once(' ')?;
    if !matches!(version.as_bytes(), [b'0'..=b'9', b'.', b'0'..=b'9'])
        || code.len() != 3
        || !code.bytes().all(|byte| byte.is_ascii_digit())
        || !reason
            .bytes()
            .all(|byte| matches!(byte, b'\t' | b' '..=b'~' | 0x80..=0xff))
    {
        return None;
    }
    code.parse().ok()
}
