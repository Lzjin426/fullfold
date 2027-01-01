//! 云同步系统安全存储：作用域键、载荷编码与可注入的隔离替身。
//!
//! 生产环境只经 gpui `App::{read,write,delete}_credentials` 存取；单元测试与
//! `devtools` 构建自动改用隔离替身（内存或显式指定的临时文件），绝不接触真实钥匙串。
//! 文件名/载荷/错误信息均不含凭据明文；`Debug` 不输出凭据。

use std::collections::BTreeMap;
#[cfg(not(target_family = "wasm"))]
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fullfold_core::{CloudSyncProvider, CloudSyncTarget};
use sha2::{Digest, Sha256};

/// 写入系统凭据条目时固定使用的账户字段（真实凭据保存在数据字节内）。
pub const CREDENTIAL_ACCOUNT: &str = "fullfold-cloud-sync";
/// 本机实例标识文件名（非敏感；按 Fullfold 版别配置目录隔离）。
pub const CREDENTIAL_INSTANCE_FILE: &str = "cloud-sync-instance-id";
const CREDENTIAL_VERSION: u64 = 1;
const MAX_INSTANCE_ID_BYTES: usize = 128;
const MAX_STORED_BYTES: usize = 64 * 1024;
const MAX_CONFLICT_BODY_BYTES: u64 = 512 * 1024;

/// 安全存储操作失败类别（不携带系统原始错误里的任何敏感值）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialFailure {
    /// 系统安全存储不可用或未授权。
    Unavailable,
    /// 用户拒绝了系统安全存储访问。
    Denied,
    /// 系统安全存储中没有对应条目。
    Missing,
    /// 保存的载荷损坏、缺失必要字段或与当前作用域不符。
    Invalid,
    /// 其他系统存储错误。
    Storage,
}

/// 规范化后的服务目标：用于安全键与载荷绑定，防止改地址后串用旧凭据。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialService {
    pub provider: CloudSyncProvider,
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub prefix: String,
    pub path_style: Option<bool>,
}

impl CredentialService {
    pub fn new(
        provider: CloudSyncProvider,
        endpoint: &str,
        bucket: &str,
        region: &str,
        prefix: &str,
        path_style: Option<bool>,
    ) -> Self {
        match provider {
            CloudSyncProvider::WebDav => Self {
                provider,
                endpoint: normalize_endpoint(endpoint),
                bucket: String::new(),
                region: "auto".to_string(),
                prefix: prefix.trim().trim_matches('/').to_string(),
                path_style: None,
            },
            CloudSyncProvider::S3 => {
                let bucket = bucket.trim().to_string();
                let region = region.trim();
                let region = if region.is_empty() {
                    "auto".to_string()
                } else {
                    region.to_string()
                };
                let prefix = prefix.trim().trim_matches('/');
                let prefix = if prefix.is_empty() {
                    super::cloud_sync::DEFAULT_CLOUD_PREFIX.to_string()
                } else {
                    prefix.to_string()
                };
                Self {
                    provider,
                    endpoint: normalize_endpoint(endpoint),
                    bucket,
                    region,
                    prefix,
                    path_style,
                }
            }
        }
    }

    pub fn provider_key(&self) -> &'static str {
        match self.provider {
            CloudSyncProvider::WebDav => "webdav",
            CloudSyncProvider::S3 => "s3",
        }
    }

    pub fn canonical(&self) -> String {
        let style = match self.path_style {
            None => "auto".to_string(),
            Some(true) => "path".to_string(),
            Some(false) => "virtual".to_string(),
        };
        format!(
            "{}\n{}\n{}\n{}\n{}\n{}",
            self.provider_key(),
            self.endpoint,
            self.bucket,
            self.region,
            self.prefix,
            style
        )
    }

    pub fn from_target(target: &CloudSyncTarget) -> Self {
        Self::new(
            target.provider,
            &target.endpoint,
            &target.bucket,
            &target.region,
            &target.prefix,
            target.path_style,
        )
    }

    pub fn from_profile(
        provider: CloudSyncProvider,
        endpoint: &str,
        bucket: &str,
        region: &str,
        prefix: &str,
    ) -> Self {
        Self::new(provider, endpoint, bucket, region, prefix, None)
    }
}

/// 规范化服务地址：去首尾空白/末尾斜杠，协议与主机小写，去默认端口，保留路径大小写。
pub fn normalize_endpoint(raw: &str) -> String {
    let trimmed = raw.trim();
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return trimmed.trim_end_matches('/').to_string();
    };
    let scheme = scheme.to_ascii_lowercase();
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    let authority = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let path = path.split(['?', '#']).next().unwrap_or("");
    let mut authority = authority.to_ascii_lowercase();
    let default_suffix = if scheme == "https" {
        ":443"
    } else if scheme == "http" {
        ":80"
    } else {
        ""
    };
    if !default_suffix.is_empty() && authority.ends_with(default_suffix) {
        let cut = authority.len() - default_suffix.len();
        authority.truncate(cut);
    }
    let path = path.trim_end_matches('/');
    if path.is_empty() {
        format!("{scheme}://{authority}")
    } else {
        format!("{scheme}://{authority}{path}")
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// 单条凭据的完整作用域与安全键（键含版别、图库、本机实例与规范化服务目标）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialLink {
    pub edition: String,
    pub library_id: String,
    pub library_root: String,
    pub instance_id: String,
    pub service: CredentialService,
    pub key: String,
    pub binding: String,
}

impl CredentialLink {
    pub fn new(
        edition: &str,
        library_id: &str,
        library_root: &str,
        instance_id: &str,
        service: CredentialService,
    ) -> Self {
        let edition = edition.trim().to_string();
        let library_id = library_id.trim().to_string();
        let library_root = library_root
            .trim()
            .trim_end_matches(['/', '\\'])
            .to_string();
        let instance_id = instance_id.trim().to_string();
        let canonical = service.canonical();
        let binding_input = format!(
            "v1\n{}\n{}\n{}\n{}\n{}",
            edition, library_id, library_root, instance_id, canonical
        );
        let binding = sha256_hex(binding_input.as_bytes());
        let instance_hash = sha256_hex(instance_id.as_bytes());
        let library_hash = sha256_hex(format!("{library_id}\n{library_root}").as_bytes());
        let target_hash = sha256_hex(canonical.as_bytes());
        let key = format!(
            "fullfold-cloud-sync:v1:{}:{}:{}:{}",
            edition,
            &instance_hash[..16],
            &library_hash[..24],
            &target_hash[..32]
        );
        Self {
            edition,
            library_id,
            library_root,
            instance_id,
            service,
            key,
            binding,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct RestoredCredential {
    pub username: String,
    pub secret: String,
    pub session_token: Option<String>,
}

impl std::fmt::Debug for RestoredCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestoredCredential")
            .field("username", &"<redacted>")
            .field("secret", &"<redacted>")
            .field(
                "session_token",
                &self.session_token.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

impl RestoredCredential {
    pub fn into_target(self, service: &CredentialService) -> CloudSyncTarget {
        CloudSyncTarget {
            provider: service.provider,
            endpoint: service.endpoint.clone(),
            bucket: service.bucket.clone(),
            region: service.region.clone(),
            prefix: service.prefix.clone(),
            path_style: service.path_style,
            username: self.username,
            secret: self.secret,
            session_token: self.session_token,
        }
    }
}

/// 编码为写入系统安全存储的数据字节（UTF-8 JSON，仅存于系统安全存储或隔离替身）。
pub fn encode_credential(
    link: &CredentialLink,
    target: &CloudSyncTarget,
) -> Result<Vec<u8>, CredentialFailure> {
    if CredentialService::from_target(target) != link.service {
        return Err(CredentialFailure::Invalid);
    }
    let value = serde_json::json!({
        "version": CREDENTIAL_VERSION,
        "binding": link.binding,
        "provider": link.service.provider_key(),
        "username": target.username,
        "secret": target.secret,
        "session_token": target.session_token.as_deref().filter(|v| !v.trim().is_empty()),
    });
    let bytes = serde_json::to_vec(&value).map_err(|_| CredentialFailure::Storage)?;
    if bytes.len() > MAX_STORED_BYTES {
        return Err(CredentialFailure::Invalid);
    }
    Ok(bytes)
}

/// 校验并解码安全存储条目；绑定必须与当前作用域完全一致。
pub fn decode_credential(
    link: &CredentialLink,
    account: &str,
    bytes: &[u8],
) -> Result<RestoredCredential, CredentialFailure> {
    if account != CREDENTIAL_ACCOUNT || bytes.len() > MAX_STORED_BYTES {
        return Err(CredentialFailure::Invalid);
    }
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| CredentialFailure::Invalid)?;
    if value.get("version").and_then(serde_json::Value::as_u64) != Some(CREDENTIAL_VERSION) {
        return Err(CredentialFailure::Invalid);
    }
    if value.get("binding").and_then(serde_json::Value::as_str) != Some(link.binding.as_str()) {
        return Err(CredentialFailure::Invalid);
    }
    if value.get("provider").and_then(serde_json::Value::as_str)
        != Some(link.service.provider_key())
    {
        return Err(CredentialFailure::Invalid);
    }
    let username = value
        .get("username")
        .and_then(serde_json::Value::as_str)
        .ok_or(CredentialFailure::Invalid)?
        .to_string();
    let secret = value
        .get("secret")
        .and_then(serde_json::Value::as_str)
        .ok_or(CredentialFailure::Invalid)?
        .to_string();
    let session_token = match value.get("session_token") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(token)) if token.trim().is_empty() => None,
        Some(serde_json::Value::String(token)) => Some(token.clone()),
        _ => return Err(CredentialFailure::Invalid),
    };
    if link.service.provider == CloudSyncProvider::S3
        && (username.trim().is_empty() || secret.is_empty())
    {
        return Err(CredentialFailure::Invalid);
    }
    Ok(RestoredCredential {
        username,
        secret,
        session_token,
    })
}

/// 异步回执代次/目标校验：图库切换、断开或重新授权后旧回执一律失效。
pub fn receipt_is_current(
    task_generation: u64,
    task_stamp: &str,
    task_profile_key: &str,
    current_generation: u64,
    current_stamp: Option<&str>,
    current_profile_key: Option<&str>,
) -> bool {
    task_generation == current_generation
        && current_stamp == Some(task_stamp)
        && current_profile_key == Some(task_profile_key)
}

/// 读取或创建本机实例标识（按当前版别配置目录隔离，权限仅当前用户）。
pub fn load_or_create_instance_id() -> Option<String> {
    #[cfg(not(target_family = "wasm"))]
    {
        let dir = crate::settings::config_dir()?;
        load_or_create_instance_id_in(&dir)
    }
    #[cfg(target_family = "wasm")]
    {
        None
    }
}

pub fn load_or_create_instance_id_in(dir: &Path) -> Option<String> {
    let path = dir.join(CREDENTIAL_INSTANCE_FILE);
    if let Ok(raw) = std::fs::read_to_string(&path) {
        let id = raw.trim().to_string();
        return valid_instance_id(&id).then_some(id);
    }
    if std::fs::create_dir_all(dir).is_err() {
        return None;
    }
    let id = fresh_instance_id();
    let tmp = dir.join(format!(
        ".{CREDENTIAL_INSTANCE_FILE}.{}.tmp",
        std::process::id()
    ));
    #[cfg(unix)]
    let write_result = {
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
            .and_then(|mut file| file.write_all(format!("{id}\n").as_bytes()))
    };
    #[cfg(not(unix))]
    let write_result = std::fs::write(&tmp, format!("{id}\n"));
    if write_result.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    let published = std::fs::hard_link(&tmp, &path);
    let _ = std::fs::remove_file(&tmp);
    match published {
        Ok(()) => Some(id),
        Err(_) => std::fs::read_to_string(&path)
            .ok()
            .map(|raw| raw.trim().to_string())
            .filter(|existing| valid_instance_id(existing)),
    }
}

fn valid_instance_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_INSTANCE_ID_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn fresh_instance_id() -> String {
    use std::hash::{BuildHasher, Hash, Hasher};
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    now.hash(&mut hasher);
    std::process::id().hash(&mut hasher);
    let seed = format!("{now}:{}:{}", std::process::id(), hasher.finish());
    format!("inst_{}", &sha256_hex(seed.as_bytes())[..32])
}

/// 隔离替身故障模拟（仅测试/devtools 可用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubstituteFailure {
    None,
    Unavailable,
    Denied,
    /// 只让删除失败，用于验证旧写入清理/断开删除失败路径。
    Delete,
}

#[derive(Clone)]
enum VaultMode {
    System,
    Substitute(Arc<SubstituteState>),
}

struct SubstituteState {
    file: Option<PathBuf>,
    failure: SubstituteFailure,
    entries: Mutex<BTreeMap<String, (String, Vec<u8>)>>,
}

/// 凭据存储入口；生产走系统安全存储，测试/devtools 构建自动隔离。
#[derive(Clone)]
pub struct CredentialVault {
    mode: VaultMode,
}

impl CredentialVault {
    pub fn system() -> Self {
        Self {
            mode: VaultMode::System,
        }
    }

    /// 运行期默认：生产构建为系统安全存储；测试与 devtools 构建永不走真实系统钥匙串。
    pub fn runtime_default() -> Self {
        #[cfg(any(test, feature = "devtools"))]
        {
            let failure = substitute_failure_from_env();
            #[cfg(not(target_family = "wasm"))]
            if let Ok(path) = std::env::var("FULLFOLD_CREDENTIAL_SUBSTITUTE_FILE") {
                let path = path.trim();
                if !path.is_empty() {
                    return Self::substitute_file(PathBuf::from(path), failure);
                }
            }
            let _ = failure;
            Self::substitute_memory(failure)
        }
        #[cfg(not(any(test, feature = "devtools")))]
        {
            Self::system()
        }
    }

    pub fn substitute_memory(failure: SubstituteFailure) -> Self {
        Self {
            mode: VaultMode::Substitute(Arc::new(SubstituteState {
                file: None,
                failure,
                entries: Mutex::new(BTreeMap::new()),
            })),
        }
    }

    pub fn substitute_file(path: PathBuf, failure: SubstituteFailure) -> Self {
        Self {
            mode: VaultMode::Substitute(Arc::new(SubstituteState {
                file: Some(path),
                failure,
                entries: Mutex::new(BTreeMap::new()),
            })),
        }
    }

    pub fn is_system(&self) -> bool {
        matches!(self.mode, VaultMode::System)
    }

    pub async fn read(
        &self,
        cx: &mut gpui_kit::AsyncApp,
        key: &str,
    ) -> Result<Option<(String, Vec<u8>)>, CredentialFailure> {
        match &self.mode {
            VaultMode::System => {
                let task = cx.update(|app| app.read_credentials(key));
                task.await
                    .map_err(|error| classify_system_error(&format!("{error:#}")))
            }
            VaultMode::Substitute(state) => {
                substitute_delay(cx).await;
                state.read(key)
            }
        }
    }

    pub async fn write(
        &self,
        cx: &mut gpui_kit::AsyncApp,
        key: &str,
        account: &str,
        data: &[u8],
    ) -> Result<(), CredentialFailure> {
        match &self.mode {
            VaultMode::System => {
                let task = cx.update(|app| app.write_credentials(key, account, data));
                task.await
                    .map_err(|error| classify_system_error(&format!("{error:#}")))
            }
            VaultMode::Substitute(state) => {
                substitute_delay(cx).await;
                state.write(key, account, data)
            }
        }
    }

    pub async fn delete(
        &self,
        cx: &mut gpui_kit::AsyncApp,
        key: &str,
    ) -> Result<(), CredentialFailure> {
        match &self.mode {
            VaultMode::System => {
                let task = cx.update(|app| app.delete_credentials(key));
                match task.await {
                    Ok(()) => Ok(()),
                    Err(error) if is_missing_system_error(&format!("{error:#}")) => Ok(()),
                    Err(error) => Err(classify_system_error(&format!("{error:#}"))),
                }
            }
            VaultMode::Substitute(state) => {
                substitute_delay(cx).await;
                state.delete(key)
            }
        }
    }
}

/// 测试/devtools 替身可注入短暂延迟，模拟系统安全存储异步读写（用于切库过期回执回归）。
async fn substitute_delay(cx: &mut gpui_kit::AsyncApp) {
    #[cfg(any(test, feature = "devtools"))]
    {
        let ms = std::env::var("FULLFOLD_CREDENTIAL_SUBSTITUTE_DELAY_MS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(0)
            .min(5_000);
        if ms > 0 {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(ms))
                .await;
        }
    }
    #[cfg(not(any(test, feature = "devtools")))]
    {
        let _ = cx;
    }
}

fn substitute_failure_from_env() -> SubstituteFailure {
    match std::env::var("FULLFOLD_CREDENTIAL_SUBSTITUTE_MODE")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "unavailable" => SubstituteFailure::Unavailable,
        "denied" => SubstituteFailure::Denied,
        "delete" => SubstituteFailure::Delete,
        _ => SubstituteFailure::None,
    }
}

fn classify_system_error(text: &str) -> CredentialFailure {
    let lower = text.to_ascii_lowercase();
    if lower.contains("cancel") || lower.contains("denied") || lower.contains("not authorized") {
        CredentialFailure::Denied
    } else if lower.contains("invalid") || lower.contains("missing") {
        CredentialFailure::Invalid
    } else {
        CredentialFailure::Unavailable
    }
}

fn is_missing_system_error(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("-25300") || lower.contains("not found") || lower.contains("errornotfound")
}

impl SubstituteState {
    fn fail_read_write(&self) -> Result<(), CredentialFailure> {
        match self.failure {
            SubstituteFailure::None | SubstituteFailure::Delete => Ok(()),
            SubstituteFailure::Unavailable => Err(CredentialFailure::Unavailable),
            SubstituteFailure::Denied => Err(CredentialFailure::Denied),
        }
    }

    fn fail_delete(&self) -> Result<(), CredentialFailure> {
        match self.failure {
            SubstituteFailure::None => Ok(()),
            SubstituteFailure::Unavailable => Err(CredentialFailure::Unavailable),
            SubstituteFailure::Denied => Err(CredentialFailure::Denied),
            SubstituteFailure::Delete => Err(CredentialFailure::Storage),
        }
    }

    fn load_entries(&self) -> Result<BTreeMap<String, (String, Vec<u8>)>, CredentialFailure> {
        let Some(path) = &self.file else {
            let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            return Ok(guard.clone());
        };
        if !path.exists() {
            return Ok(BTreeMap::new());
        }
        let text = std::fs::read_to_string(path).map_err(|_| CredentialFailure::Storage)?;
        let root: serde_json::Value =
            serde_json::from_str(&text).map_err(|_| CredentialFailure::Storage)?;
        let mut out = BTreeMap::new();
        if let Some(entries) = root.get("entries").and_then(serde_json::Value::as_object) {
            for (key, value) in entries {
                let Some(account) = value.get("account").and_then(serde_json::Value::as_str) else {
                    continue;
                };
                let Some(hex) = value.get("data_hex").and_then(serde_json::Value::as_str) else {
                    continue;
                };
                if let Some(data) = hex_decode(hex) {
                    out.insert(key.clone(), (account.to_string(), data));
                }
            }
        }
        Ok(out)
    }

    fn save_entries(
        &self,
        entries: &BTreeMap<String, (String, Vec<u8>)>,
    ) -> Result<(), CredentialFailure> {
        let Some(path) = &self.file else {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            *guard = entries.clone();
            return Ok(());
        };
        let mut object = serde_json::Map::new();
        for (key, (account, data)) in entries {
            object.insert(
                key.clone(),
                serde_json::json!({"account": account, "data_hex": hex_encode(data)}),
            );
        }
        let body = serde_json::json!({"entries": object}).to_string();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| CredentialFailure::Storage)?;
        }
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        std::fs::write(&tmp, body).map_err(|_| CredentialFailure::Storage)?;
        std::fs::rename(&tmp, path).map_err(|_| {
            let _ = std::fs::remove_file(&tmp);
            CredentialFailure::Storage
        })
    }

    fn read(&self, key: &str) -> Result<Option<(String, Vec<u8>)>, CredentialFailure> {
        self.fail_read_write()?;
        Ok(self.load_entries()?.get(key).cloned())
    }

    fn write(&self, key: &str, account: &str, data: &[u8]) -> Result<(), CredentialFailure> {
        self.fail_read_write()?;
        if data.len() > MAX_STORED_BYTES {
            return Err(CredentialFailure::Invalid);
        }
        let mut entries = self.load_entries()?;
        entries.insert(key.to_string(), (account.to_string(), data.to_vec()));
        self.save_entries(&entries)
    }

    fn delete(&self, key: &str) -> Result<(), CredentialFailure> {
        self.fail_delete()?;
        let mut entries = self.load_entries()?;
        entries.remove(key);
        self.save_entries(&entries)
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks(2) {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}

/// 正文冲突副本的相对路径判定：仅 `conflict-*content.md` 视为可安全在应用内查看的正文。
pub fn is_body_conflict_path(relative: &str) -> bool {
    let base = relative.rsplit('/').next().unwrap_or(relative);
    base.starts_with("conflict-") && base.ends_with("content.md")
}

/// 后台读取正文冲突副本：只允许图库目录内的普通文件、限定大小与 UTF-8 文本。
pub fn read_conflict_body_text(root: &Path, path: &Path) -> Result<String, String> {
    #[cfg(target_family = "wasm")]
    {
        let _ = (root, path);
        return Err("网页演示不支持读取本地冲突原稿".to_string());
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let meta =
            std::fs::symlink_metadata(path).map_err(|_| "无法读取正文原稿文件".to_string())?;
        if !meta.file_type().is_file() {
            return Err("正文原稿必须是普通文件".to_string());
        }
        let base = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if !(base.starts_with("conflict-") && base.ends_with("content.md")) {
            return Err("仅支持查看正文冲突副本".to_string());
        }
        if meta.len() > MAX_CONFLICT_BODY_BYTES {
            return Err("正文原稿超过 512 KiB，无法在设置页内预览".to_string());
        }
        let root_canon =
            std::fs::canonicalize(root).map_err(|_| "无法确认当前图库目录".to_string())?;
        let file_canon =
            std::fs::canonicalize(path).map_err(|_| "无法确认正文原稿路径".to_string())?;
        if !file_canon.starts_with(&root_canon) {
            return Err("正文原稿不在当前图库目录内".to_string());
        }
        let bytes = std::fs::read(&file_canon).map_err(|_| "读取正文原稿失败".to_string())?;
        String::from_utf8(bytes).map_err(|_| "正文原稿不是有效 UTF-8 文本".to_string())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cloud_credentials_tests.rs"]
mod tests;
