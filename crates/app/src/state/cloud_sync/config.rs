//! 云同步连接配置（非密）与密钥载荷模型、库外原子读写与凭据账户推导。
//!
//! 连接配置落在 `<config_dir>/sync/libraries/<library_id>/connection.json`，
//! 只含端点/桶/目录等非密信息；真正的 Access Key/密码/连接密钥只经
//! [`crate::platform::secrets::SecretStore`] 存取，绝不出现在 JSON、日志或错误里。
//! 本模块手写 JSON 映射（app crate 不直接依赖 serde，仅用 serde_json）。

use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fullfold_core::config::edition::Edition;
use fullfold_core::sync::{SyncBackend, SyncPaths};
use serde_json::{json, Value};

pub use crate::platform::secrets::cloud_secret_account;

/// 连接配置文件文件名（位于库外 `<config_dir>/sync/libraries/<id>/`）。
pub const CONNECTION_FILE_NAME: &str = "connection.json";
/// 连接配置 schema 版本。
pub const CONNECTION_CONFIG_VERSION: u32 = 1;
/// 默认 S3 区域。
pub const DEFAULT_S3_REGION: &str = "auto";
/// 默认 S3 对象前缀。
pub const DEFAULT_S3_PREFIX: &str = "fullfold";
/// 默认 WebDAV 同步目录。
pub const DEFAULT_WEBDAV_DIRECTORY: &str = "/Fullfold";

/// 云同步后端类型（与界面选择项一一对应）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudBackendKind {
    /// S3 兼容对象存储。
    S3,
    /// WebDAV（坚果云 / Nextcloud / 群晖等）。
    WebDav,
    /// 自建中转（后续版本接入）。
    SelfHosted,
}

impl CloudBackendKind {
    /// 映射到核心同步后端的用户文案分类。
    pub fn sync_backend(self) -> SyncBackend {
        match self {
            Self::S3 => SyncBackend::S3,
            Self::WebDav => SyncBackend::WebDav,
            Self::SelfHosted => SyncBackend::SelfHosted,
        }
    }

    /// 界面展示用的后端名称。
    pub fn display_name(self) -> &'static str {
        match self {
            Self::S3 => "S3",
            Self::WebDav => "WebDAV",
            Self::SelfHosted => "自部署",
        }
    }

    fn json_tag(self) -> &'static str {
        match self {
            Self::S3 => "s3",
            Self::WebDav => "web_dav",
            Self::SelfHosted => "self_hosted",
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "s3" => Some(Self::S3),
            "web_dav" | "webdav" => Some(Self::WebDav),
            "self_hosted" => Some(Self::SelfHosted),
            _ => None,
        }
    }
}

fn new_connection_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("conn_{ms:x}{seq:04x}")
}

/// 非密云同步连接配置；可安全写入 `connection.json` 与界面展示。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloudConnectionConfig {
    /// S3 兼容对象存储。
    S3 {
        /// 连接 ID（`conn_...`）。
        id: String,
        /// 用户可读标签。
        label: String,
        /// 服务地址（`http(s)://...`）。
        endpoint: String,
        /// 存储桶。
        bucket: String,
        /// 区域（默认 `auto`）。
        region: String,
        /// 对象前缀（默认 `fullfold`）。
        prefix: String,
        /// 寻址方式覆盖（`None` 自动判断）。
        path_style: Option<bool>,
    },
    /// WebDAV 服务器。
    WebDav {
        /// 连接 ID。
        id: String,
        /// 用户可读标签。
        label: String,
        /// 服务根地址。
        url: String,
        /// 同步目录（默认 `/Fullfold`）。
        directory: String,
    },
    /// 自部署中转（后续版本接入）。
    SelfHosted {
        /// 连接 ID。
        id: String,
        /// 用户可读标签。
        label: String,
        /// 服务器地址。
        endpoint: String,
    },
}

impl CloudConnectionConfig {
    /// 新建 S3 连接配置（自动生成连接 ID）。
    pub fn new_s3(
        label: impl Into<String>,
        endpoint: impl Into<String>,
        bucket: impl Into<String>,
        region: impl Into<String>,
        prefix: impl Into<String>,
    ) -> Self {
        let region = region.into();
        let prefix = prefix.into();
        Self::S3 {
            id: new_connection_id(),
            label: label.into(),
            endpoint: endpoint.into(),
            bucket: bucket.into(),
            region: if region.trim().is_empty() {
                DEFAULT_S3_REGION.to_string()
            } else {
                region
            },
            prefix: if prefix.trim().is_empty() {
                DEFAULT_S3_PREFIX.to_string()
            } else {
                prefix
            },
            path_style: None,
        }
    }

    /// 新建 WebDAV 连接配置（自动生成连接 ID）。
    pub fn new_webdav(
        label: impl Into<String>,
        url: impl Into<String>,
        directory: impl Into<String>,
    ) -> Self {
        let directory = directory.into();
        Self::WebDav {
            id: new_connection_id(),
            label: label.into(),
            url: url.into(),
            directory: if directory.trim().is_empty() {
                DEFAULT_WEBDAV_DIRECTORY.to_string()
            } else {
                directory
            },
        }
    }

    /// 新建自部署连接配置（自动生成连接 ID）。
    pub fn new_self_hosted(label: impl Into<String>, endpoint: impl Into<String>) -> Self {
        Self::SelfHosted {
            id: new_connection_id(),
            label: label.into(),
            endpoint: endpoint.into(),
        }
    }

    /// 连接 ID。
    pub fn id(&self) -> &str {
        match self {
            Self::S3 { id, .. } | Self::WebDav { id, .. } | Self::SelfHosted { id, .. } => id,
        }
    }

    /// 连接标签。
    pub fn label(&self) -> &str {
        match self {
            Self::S3 { label, .. } | Self::WebDav { label, .. } | Self::SelfHosted { label, .. } => {
                label
            }
        }
    }

    /// 连接类型。
    pub fn kind(&self) -> CloudBackendKind {
        match self {
            Self::S3 { .. } => CloudBackendKind::S3,
            Self::WebDav { .. } => CloudBackendKind::WebDav,
            Self::SelfHosted { .. } => CloudBackendKind::SelfHosted,
        }
    }

    /// 侧栏/卡片用的一行地址摘要（绝不含密钥；URL 内嵌 userinfo 也会脱敏）。
    pub fn address_summary(&self) -> String {
        match self {
            Self::S3 {
                endpoint,
                bucket,
                region,
                prefix,
                ..
            } => {
                let endpoint = redact_url_userinfo(endpoint);
                let prefix = prefix.trim_matches('/');
                if prefix.is_empty() || prefix == DEFAULT_S3_PREFIX {
                    format!("{} · {} · {}", endpoint, bucket.trim(), region.trim())
                } else {
                    format!("{} · {} · {} · {}", endpoint, bucket.trim(), region.trim(), prefix)
                }
            }
            Self::WebDav { url, directory, .. } => {
                format!("{} · {}", redact_url_userinfo(url), directory.trim())
            }
            Self::SelfHosted { endpoint, .. } => redact_url_userinfo(endpoint),
        }
    }

    /// 展示标题：优先用户标签，否则后端类型。
    pub fn display_label(&self) -> String {
        let label = self.label().trim();
        if label.is_empty() {
            format!("{} 云同步", self.kind().display_name())
        } else {
            label.to_string()
        }
    }

    /// 归一化非密配置：自部署地址去首尾空白与末尾 `/`；其它后端保持不变。
    pub fn normalized(self) -> Self {
        match self {
            Self::SelfHosted {
                id,
                label,
                endpoint,
            } => Self::SelfHosted {
                id,
                label,
                endpoint: endpoint.trim().trim_end_matches('/').to_string(),
            },
            other => other,
        }
    }

    /// 校验非密配置字段（不含密钥）；错误文案可直接展示给用户。
    pub fn validate(&self) -> Result<(), String> {
        if self.id().trim().is_empty() {
            return Err("连接 ID 不能为空。".to_string());
        }
        match self {
            Self::S3 {
                endpoint, bucket, ..
            } => {
                validate_http_base(endpoint, "S3 服务地址")?;
                if bucket.trim().is_empty() {
                    return Err("请填写存储桶名称。".to_string());
                }
                if bucket.contains('/') {
                    return Err("存储桶名称不能包含 /。".to_string());
                }
                Ok(())
            }
            Self::WebDav { url, directory, .. } => {
                validate_http_base(url, "WebDAV 地址")?;
                if directory.trim().is_empty() {
                    return Err("请填写 WebDAV 同步目录。".to_string());
                }
                Ok(())
            }
            Self::SelfHosted { endpoint, .. } => validate_self_hosted_endpoint(endpoint),
        }
    }

    /// 用于展示或日志的脱敏摘要（本结构不含密钥）。
    pub fn redacted_log_line(&self) -> String {
        format!(
            "{} ({}) {}",
            self.display_label(),
            self.kind().display_name(),
            self.address_summary()
        )
    }

    fn to_json(&self) -> Value {
        match self {
            Self::S3 {
                id,
                label,
                endpoint,
                bucket,
                region,
                prefix,
                path_style,
            } => json!({
                "v": CONNECTION_CONFIG_VERSION,
                "kind": self.kind().json_tag(),
                "id": id,
                "label": label,
                "endpoint": endpoint,
                "bucket": bucket,
                "region": region,
                "prefix": prefix,
                "path_style": path_style,
            }),
            Self::WebDav {
                id,
                label,
                url,
                directory,
            } => json!({
                "v": CONNECTION_CONFIG_VERSION,
                "kind": self.kind().json_tag(),
                "id": id,
                "label": label,
                "url": url,
                "directory": directory,
            }),
            Self::SelfHosted {
                id,
                label,
                endpoint,
            } => json!({
                "v": CONNECTION_CONFIG_VERSION,
                "kind": self.kind().json_tag(),
                "id": id,
                "label": label,
                "endpoint": endpoint,
            }),
        }
    }

    fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let text = |key: &str| -> String {
            object
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let id = text("id");
        let label = text("label");
        let kind = CloudBackendKind::from_tag(object.get("kind").and_then(Value::as_str)?)?;
        let config = match kind {
            CloudBackendKind::S3 => {
                let region = text("region");
                let prefix = text("prefix");
                Self::S3 {
                    id,
                    label,
                    endpoint: text("endpoint"),
                    bucket: text("bucket"),
                    region: if region.trim().is_empty() {
                        DEFAULT_S3_REGION.to_string()
                    } else {
                        region
                    },
                    prefix: if prefix.trim().is_empty() {
                        DEFAULT_S3_PREFIX.to_string()
                    } else {
                        prefix
                    },
                    path_style: object.get("path_style").and_then(Value::as_bool),
                }
            }
            CloudBackendKind::WebDav => {
                let directory = text("directory");
                Self::WebDav {
                    id,
                    label,
                    url: text("url"),
                    directory: if directory.trim().is_empty() {
                        DEFAULT_WEBDAV_DIRECTORY.to_string()
                    } else {
                        directory
                    },
                }
            }
            CloudBackendKind::SelfHosted => Self::SelfHosted {
                id,
                label,
                endpoint: text("endpoint"),
            },
        };
        if config.id().trim().is_empty() {
            return None;
        }
        Some(config)
    }
}

fn redact_url_userinfo(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(scheme_end) = trimmed.find("://") {
        let rest = &trimmed[scheme_end + 3..];
        if let Some(at) = rest.find('@') {
            return format!("{}://<redacted>@{}", &trimmed[..scheme_end], &rest[at + 1..]);
        }
    }
    trimmed.to_string()
}

/// 自部署服务地址校验：http(s)、主机非空、无 userinfo/查询参数/锚点/空白字符。
fn validate_self_hosted_endpoint(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    validate_http_base(trimmed, "服务器地址")?;
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("服务器地址不能包含空白或控制字符。".to_string());
    }
    let after_scheme = trimmed
        .find("://")
        .map(|index| &trimmed[index + 3..])
        .unwrap_or("");
    if after_scheme.contains('?') {
        return Err("服务器地址不能带查询参数。".to_string());
    }
    if after_scheme.contains('#') {
        return Err("服务器地址不能带锚点。".to_string());
    }
    let authority = after_scheme.split('/').next().unwrap_or("");
    if authority.is_empty() {
        return Err("服务器地址缺少有效主机名。".to_string());
    }
    Ok(())
}

fn validate_http_base(raw: &str, field: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = if let Some(rest) = lower.strip_prefix("https://") {
        &trimmed[trimmed.len() - rest.len()..]
    } else if let Some(rest) = lower.strip_prefix("http://") {
        &trimmed[trimmed.len() - rest.len()..]
    } else {
        return Err(format!("{field}必须以 http:// 或 https:// 开头。"));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return Err(format!("{field}缺少有效主机名。"));
    }
    if authority.contains('@') {
        return Err(format!("{field}中不要内嵌用户名或密码，请分别填写凭据。"));
    }
    Ok(())
}

/// 云同步连接密钥载荷；`Debug` 永远脱敏，序列化后只写入系统凭据存储。
#[derive(Clone, PartialEq, Eq)]
pub enum CloudSecret {
    /// S3 Access Key。
    S3 {
        /// Access Key ID。
        access_key_id: String,
        /// Secret Key。
        secret_key: String,
    },
    /// WebDAV 账号与应用密码。
    WebDav {
        /// 用户名（或邮箱）。
        username: String,
        /// 应用密码。
        password: String,
    },
    /// 自部署连接密钥。
    SelfHosted {
        /// 连接密钥。
        connection_key: String,
    },
}

impl CloudSecret {
    /// 构造 S3 密钥。
    pub fn s3(access_key_id: impl Into<String>, secret_key: impl Into<String>) -> Self {
        Self::S3 {
            access_key_id: access_key_id.into(),
            secret_key: secret_key.into(),
        }
    }

    /// 构造 WebDAV 账号密码。
    pub fn webdav(username: impl Into<String>, password: impl Into<String>) -> Self {
        Self::WebDav {
            username: username.into(),
            password: password.into(),
        }
    }

    /// 构造自部署连接密钥。
    pub fn self_hosted(connection_key: impl Into<String>) -> Self {
        Self::SelfHosted {
            connection_key: connection_key.into(),
        }
    }

    /// 密钥载荷类型。
    pub fn kind(&self) -> CloudBackendKind {
        match self {
            Self::S3 { .. } => CloudBackendKind::S3,
            Self::WebDav { .. } => CloudBackendKind::WebDav,
            Self::SelfHosted { .. } => CloudBackendKind::SelfHosted,
        }
    }

    /// 校验密钥字段非空且与连接类型匹配。
    pub fn validate_for(&self, kind: CloudBackendKind) -> Result<(), String> {
        if self.kind() != kind {
            return Err("凭据类型与连接方式不匹配，请重新填写。".to_string());
        }
        match self {
            Self::S3 {
                access_key_id,
                secret_key,
            } => {
                if access_key_id.trim().is_empty() || secret_key.is_empty() {
                    return Err("请填写 Access Key ID 和 Secret Key。".to_string());
                }
                Ok(())
            }
            Self::WebDav { username, password } => {
                if username.trim().is_empty() || password.is_empty() {
                    return Err("请填写 WebDAV 账号和应用密码。".to_string());
                }
                Ok(())
            }
            Self::SelfHosted { connection_key } => {
                let trimmed = connection_key.trim();
                if trimmed.is_empty() {
                    return Err("请填写连接密钥。".to_string());
                }
                if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
                    return Err("连接密钥不能包含空白或控制字符。".to_string());
                }
                Ok(())
            }
        }
    }

    fn to_json(&self) -> Value {
        match self {
            Self::S3 {
                access_key_id,
                secret_key,
            } => json!({
                "kind": "s3",
                "access_key_id": access_key_id,
                "secret_key": secret_key,
            }),
            Self::WebDav { username, password } => json!({
                "kind": "web_dav",
                "username": username,
                "password": password,
            }),
            Self::SelfHosted { connection_key } => json!({
                "kind": "self_hosted",
                "connection_key": connection_key,
            }),
        }
    }

    fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        let text = |key: &str| -> String {
            object
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let kind = CloudBackendKind::from_tag(object.get("kind").and_then(Value::as_str)?)?;
        Some(match kind {
            CloudBackendKind::S3 => Self::S3 {
                access_key_id: text("access_key_id"),
                secret_key: text("secret_key"),
            },
            CloudBackendKind::WebDav => Self::WebDav {
                username: text("username"),
                password: text("password"),
            },
            CloudBackendKind::SelfHosted => Self::SelfHosted {
                connection_key: text("connection_key"),
            },
        })
    }

    /// 序列化为写入凭据存储的 JSON 文本；失败错误不含密钥。
    pub fn to_store_string(&self) -> Result<String, String> {
        serde_json::to_string(&self.to_json()).map_err(|_| "凭据序列化失败".to_string())
    }

    /// 从凭据存储文本解析；失败错误不含密钥。
    pub fn from_store_str(raw: &str) -> Result<Self, String> {
        let value: Value =
            serde_json::from_str(raw).map_err(|_| "凭据内容无法解析，请重新连接。".to_string())?;
        Self::from_json(&value).ok_or_else(|| "凭据内容无法解析，请重新连接。".to_string())
    }
}

impl fmt::Debug for CloudSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::S3 { .. } => f.write_str("CloudSecret::S3(<redacted>)"),
            Self::WebDav { .. } => f.write_str("CloudSecret::WebDav(<redacted>)"),
            Self::SelfHosted { .. } => f.write_str("CloudSecret::SelfHosted(<redacted>)"),
        }
    }
}

/// 指定库的 `connection.json` 路径。
pub fn connection_path(config_dir: &Path, library_id: &str) -> PathBuf {
    SyncPaths::for_library(config_dir, library_id)
        .library_dir()
        .join(CONNECTION_FILE_NAME)
}

/// 指定库与连接的凭据账户名。
pub fn secret_account_for(
    edition: Edition,
    library_id: &str,
    connection: &CloudConnectionConfig,
) -> String {
    cloud_secret_account(edition, library_id, connection.id())
}

/// 读取连接配置；缺失或损坏一律返回 `None`（回退未连接状态）。
pub fn load_connection(config_dir: &Path, library_id: &str) -> Option<CloudConnectionConfig> {
    let path = connection_path(config_dir, library_id);
    let bytes = fs::read(&path).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    CloudConnectionConfig::from_json(&value)
}

/// 原子写入连接配置（不含任何密钥）。
pub fn save_connection(
    config_dir: &Path,
    library_id: &str,
    config: &CloudConnectionConfig,
) -> Result<(), String> {
    config.validate()?;
    let path = connection_path(config_dir, library_id);
    let mut body = serde_json::to_vec_pretty(&config.to_json())
        .map_err(|_| "连接配置序列化失败".to_string())?;
    body.push(b'\n');
    atomic_write(&path, &body)
}

/// 删除连接配置；不存在视为成功。
pub fn delete_connection(config_dir: &Path, library_id: &str) -> Result<(), String> {
    let path = connection_path(config_dir, library_id);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("删除连接配置失败".to_string()),
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "连接配置路径没有父目录".to_string())?;
    fs::create_dir_all(parent).map_err(|_| "无法创建同步配置目录".to_string())?;
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(
        ".{CONNECTION_FILE_NAME}.{}.{seq}.tmp",
        std::process::id()
    ));
    let result = (|| -> Result<(), String> {
        let mut file = fs::File::create(&tmp).map_err(|_| "无法写入连接配置".to_string())?;
        file.write_all(bytes)
            .map_err(|_| "无法写入连接配置".to_string())?;
        file.sync_all().map_err(|_| "无法写入连接配置".to_string())?;
        drop(file);
        fs::rename(&tmp, path).map_err(|_| "无法保存连接配置".to_string())?;
        #[cfg(unix)]
        if let Ok(dir) = fs::File::open(parent) {
            let _ = dir.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

