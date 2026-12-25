//! 云同步凭据存储：只保存连接密钥（S3/WebDAV/自部署），绝不写入图库、日志或连接配置。
//!
//! - Windows：系统「凭据管理器」（`CredWriteW`/`CredReadW`/`CredDeleteW`，通用凭据，
//!   本机持久化；磁盘上由 DPAPI 保护，应用不落明文）；
//! - macOS：系统钥匙串（经 `security-framework` 直接调用 Keychain `SecItem*` API；
//!   密钥只作为内存字节传递给系统调用，不进入命令行参数、环境变量或临时文件）；
//! - Linux / 其它 Unix：`<config_dir>/sync/secret-<hash>.json`，权限收紧到 `0600`
//!   （平台限制：文件权限只防其他用户，不提供系统级密钥链保护）；
//! - 测试可注入 [`InMemorySecretStore`]。
//!
//! 任何错误的文案都不包含凭据值；`Debug` 输出同样脱敏。

use std::fmt;

use fullfold_core::config::edition::Edition;

/// 系统钥匙串中的服务名（macOS Keychain generic password service）。
pub const CLOUD_SECRET_SERVICE: &str = "fullfold.cloud-sync";

/// 生成凭据账户名：`fullfold.cloud-sync.<edition>.<library_id>.<connection_id>`。
pub fn cloud_secret_account(edition: Edition, library_id: &str, connection_id: &str) -> String {
    format!(
        "fullfold.cloud-sync.{}.{}.{}",
        edition.tag(),
        library_id.trim(),
        connection_id.trim()
    )
}

/// 云同步凭据读写抽象（生产走系统凭据存储，测试走内存实现）。
pub trait SecretStore: Send + Sync {
    /// 写入或覆盖一条凭据。
    fn save(&self, account: &str, value: &str) -> Result<(), String>;
    /// 读取一条凭据；不存在返回 `Ok(None)`。
    fn load(&self, account: &str) -> Result<Option<String>, String>;
    /// 删除一条凭据；不存在视为成功。
    fn delete(&self, account: &str) -> Result<(), String>;
}

/// 生产凭据存储：按目标平台选择系统凭据管理器 / 钥匙串 / 受限权限文件。
#[derive(Clone, Copy, Default)]
pub struct CloudSecretStore;

impl CloudSecretStore {
    /// 构造生产凭据存储。
    pub fn new() -> Self {
        Self
    }

    /// 写入或覆盖一条凭据。
    pub fn save(&self, account: &str, value: &str) -> Result<(), String> {
        <Self as SecretStore>::save(self, account, value)
    }

    /// 读取一条凭据；不存在返回 `Ok(None)`。
    pub fn load(&self, account: &str) -> Result<Option<String>, String> {
        <Self as SecretStore>::load(self, account)
    }

    /// 删除一条凭据；不存在视为成功。
    pub fn delete(&self, account: &str) -> Result<(), String> {
        <Self as SecretStore>::delete(self, account)
    }
}

impl fmt::Debug for CloudSecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CloudSecretStore(<system>)")
    }
}

impl SecretStore for CloudSecretStore {
    fn save(&self, account: &str, value: &str) -> Result<(), String> {
        if account.trim().is_empty() {
            return Err("凭据账户名为空".to_string());
        }
        #[cfg(feature = "devtools")]
        if let Some(path) = devtools_secret_file() {
            return devtools_file::save(&path, account, value);
        }
        sys::save(account, value)
    }

    fn load(&self, account: &str) -> Result<Option<String>, String> {
        if account.trim().is_empty() {
            return Ok(None);
        }
        #[cfg(feature = "devtools")]
        if let Some(path) = devtools_secret_file() {
            return devtools_file::load(&path, account);
        }
        sys::load(account)
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        if account.trim().is_empty() {
            return Ok(());
        }
        #[cfg(feature = "devtools")]
        if let Some(path) = devtools_secret_file() {
            return devtools_file::delete(&path, account);
        }
        sys::delete(account)
    }
}

/// devtools 真窗验收专用：设置 `FULLFOLD_DEVTOOLS_SECRET_FILE` 后，凭据读写改走隔离 JSON 文件，
/// 不触碰系统钥匙串；正式构建（未启用 `devtools`）完全不编入。
#[cfg(feature = "devtools")]
fn devtools_secret_file() -> Option<std::path::PathBuf> {
    std::env::var_os("FULLFOLD_DEVTOOLS_SECRET_FILE")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
}

#[cfg(feature = "devtools")]
mod devtools_file {
    use std::collections::BTreeMap;
    use std::path::Path;

    fn read(path: &Path) -> BTreeMap<String, String> {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write(path: &Path, map: &BTreeMap<String, String>) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| "无法创建隔离凭据目录".to_string())?;
        }
        let body = serde_json::to_vec(map).map_err(|_| "隔离凭据序列化失败".to_string())?;
        std::fs::write(path, body).map_err(|_| "写入隔离凭据失败".to_string())
    }

    pub(super) fn save(path: &Path, account: &str, value: &str) -> Result<(), String> {
        let mut map = read(path);
        map.insert(account.to_string(), value.to_string());
        write(path, &map)
    }

    pub(super) fn load(path: &Path, account: &str) -> Result<Option<String>, String> {
        Ok(read(path).get(account).cloned())
    }

    pub(super) fn delete(path: &Path, account: &str) -> Result<(), String> {
        let mut map = read(path);
        if map.remove(account).is_some() {
            write(path, &map)?;
        }
        Ok(())
    }
}

/// 内存凭据存储（测试与演练用；`Debug` 只显示条数，不泄露值）。
#[derive(Default)]
pub struct InMemorySecretStore {
    entries: std::sync::Mutex<std::collections::BTreeMap<String, String>>,
}

impl InMemorySecretStore {
    /// 构造空的内存凭据存储。
    pub fn new() -> Self {
        Self::default()
    }

    /// 当前已保存的账户名列表（不含值，供测试核对清理结果）。
    pub fn accounts(&self) -> Vec<String> {
        self.entries
            .lock()
            .map(|map| map.keys().cloned().collect())
            .unwrap_or_default()
    }
}

impl fmt::Debug for InMemorySecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.entries.lock().map(|map| map.len()).unwrap_or(0);
        write!(f, "InMemorySecretStore {{ entries: {count} }}")
    }
}

impl SecretStore for InMemorySecretStore {
    fn save(&self, account: &str, value: &str) -> Result<(), String> {
        let mut map = self
            .entries
            .lock()
            .map_err(|_| "内存凭据存储不可用".to_string())?;
        map.insert(account.to_string(), value.to_string());
        Ok(())
    }

    fn load(&self, account: &str) -> Result<Option<String>, String> {
        let map = self
            .entries
            .lock()
            .map_err(|_| "内存凭据存储不可用".to_string())?;
        Ok(map.get(account).cloned())
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        let mut map = self
            .entries
            .lock()
            .map_err(|_| "内存凭据存储不可用".to_string())?;
        map.remove(account);
        Ok(())
    }
}

// ---------------------------------------------------------------- Windows 凭据管理器

#[cfg(target_os = "windows")]
mod sys {
    use windows::core::{HRESULT, PCWSTR, PWSTR};
    use windows::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
        CRED_TYPE_GENERIC,
    };

    /// `ERROR_NOT_FOUND`：凭据不存在。
    const ERROR_NOT_FOUND: u32 = 1168;

    fn wide_null(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn is_not_found(error: &windows::core::Error) -> bool {
        error.code() == HRESULT::from_win32(ERROR_NOT_FOUND)
    }

    pub(super) fn save(account: &str, value: &str) -> Result<(), String> {
        let mut target = wide_null(account);
        let mut blob = value.as_bytes().to_vec();
        let cred = CREDENTIALW {
            Flags: Default::default(),
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(target.as_mut_ptr()),
            Comment: PWSTR::null(),
            LastWritten: Default::default(),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: if blob.is_empty() {
                std::ptr::null_mut()
            } else {
                blob.as_mut_ptr()
            },
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: std::ptr::null_mut(),
            TargetAlias: PWSTR::null(),
            UserName: PWSTR::null(),
        };
        let result = unsafe { CredWriteW(&cred, 0) };
        // 本地明文缓冲用后清零，避免残留在堆上。
        blob.fill(0);
        target.fill(0);
        result.map_err(|error| format!("写入系统凭据失败（错误码 {:#x}）", error.code().0))
    }

    pub(super) fn load(account: &str) -> Result<Option<String>, String> {
        let target = wide_null(account);
        let mut raw: *mut CREDENTIALW = std::ptr::null_mut();
        let result = unsafe {
            CredReadW(
                PCWSTR(target.as_ptr()),
                CRED_TYPE_GENERIC,
                None,
                &mut raw as *mut *mut CREDENTIALW,
            )
        };
        if let Err(error) = result {
            if is_not_found(&error) {
                return Ok(None);
            }
            return Err(format!("读取系统凭据失败（错误码 {:#x}）", error.code().0));
        }
        if raw.is_null() {
            return Ok(None);
        }
        // CredReadW 分配的结构与 blob 必须由 CredFree 释放。
        let parsed = unsafe {
            let cred = &*raw;
            let size = cred.CredentialBlobSize as usize;
            let bytes = if size == 0 || cred.CredentialBlob.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts(cred.CredentialBlob, size).to_vec()
            };
            CredFree(raw as *const core::ffi::c_void);
            String::from_utf8(bytes)
        };
        parsed
            .map(Some)
            .map_err(|_| "系统凭据内容已损坏，请重新保存连接信息".to_string())
    }

    pub(super) fn delete(account: &str) -> Result<(), String> {
        let target = wide_null(account);
        let result = unsafe {
            CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None)
        };
        match result {
            Ok(()) => Ok(()),
            Err(error) if is_not_found(&error) => Ok(()),
            Err(error) => Err(format!("删除系统凭据失败（错误码 {:#x}）", error.code().0)),
        }
    }
}

// ---------------------------------------------------------------- macOS 钥匙串

#[cfg(target_os = "macos")]
mod sys {
    use security_framework::base::Error as SecurityError;
    use security_framework::passwords::{
        delete_generic_password, generic_password, set_generic_password, PasswordOptions,
    };

    /// `errSecItemNotFound`：钥匙串中不存在对应条目。
    const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

    fn is_not_found(error: &SecurityError) -> bool {
        error.code() == ERR_SEC_ITEM_NOT_FOUND
    }

    pub(super) fn save(account: &str, value: &str) -> Result<(), String> {
        // 直接调用 Keychain API（SecItemAdd/SecItemUpdate）：密钥只经内存字节传入，
        // 绝不进入进程参数、环境变量或临时文件，也不记录错误详情中的任何凭据。
        set_generic_password(super::CLOUD_SECRET_SERVICE, account, value.as_bytes())
            .map_err(|error| {
                format!("写入系统钥匙串失败（错误码 {}）", error.code())
            })
    }

    pub(super) fn load(account: &str) -> Result<Option<String>, String> {
        let options = PasswordOptions::new_generic_password(super::CLOUD_SECRET_SERVICE, account);
        match generic_password(options) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| "系统钥匙串凭据内容已损坏，请重新保存连接信息".to_string()),
            Err(error) if is_not_found(&error) => Ok(None),
            Err(error) => Err(format!("读取系统钥匙串失败（错误码 {}）", error.code())),
        }
    }

    pub(super) fn delete(account: &str) -> Result<(), String> {
        match delete_generic_password(super::CLOUD_SECRET_SERVICE, account) {
            Ok(()) => Ok(()),
            Err(error) if is_not_found(&error) => Ok(()),
            Err(error) => Err(format!("删除系统钥匙串条目失败（错误码 {}）", error.code())),
        }
    }
}

// ---------------------------------------------------------------- Linux / 其它 Unix

#[cfg(all(unix, not(target_os = "macos")))]
mod sys {
    use std::fs;
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use sha2::{Digest, Sha256};

    use crate::edition;

    /// 平台限制：Linux 桌面没有统一可用的密钥链；凭据文件落在
    /// `<config_dir>/sync/secret-<hash>.json`，权限 `0600`，只防其他本机用户读取。
    fn secret_dir() -> Result<PathBuf, String> {
        let dir = fullfold_core::config::paths::config_dir_for(edition::current())
            .ok_or_else(|| "无法定位应用配置目录".to_string())?;
        Ok(dir.join("sync"))
    }

    fn secret_path(account: &str) -> Result<PathBuf, String> {
        let mut hasher = Sha256::new();
        hasher.update(account.as_bytes());
        let digest = hasher.finalize();
        let mut name = String::from("secret-");
        for byte in &digest[..16] {
            name.push_str(&format!("{byte:02x}"));
        }
        name.push_str(".json");
        Ok(secret_dir()?.join(name))
    }

    fn atomic_write_private(path: &std::path::Path, body: &[u8]) -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt;
        let parent = path
            .parent()
            .ok_or_else(|| "凭据路径没有父目录".to_string())?;
        fs::create_dir_all(parent).map_err(|_| "无法创建凭据目录".to_string())?;
        let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(".secret-{}-{seq}.tmp", std::process::id()));
        let result = (|| -> Result<(), String> {
            let mut file = fs::File::create(&tmp).map_err(|_| "无法写入凭据文件".to_string())?;
            let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
            file.write_all(body)
                .map_err(|_| "无法写入凭据文件".to_string())?;
            file.sync_all().map_err(|_| "无法写入凭据文件".to_string())?;
            drop(file);
            fs::rename(&tmp, path).map_err(|_| "无法保存凭据文件".to_string())?;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }

    pub(super) fn save(account: &str, value: &str) -> Result<(), String> {
        let path = secret_path(account)?;
        let body = serde_json::to_vec(&serde_json::json!({
            "account": account,
            "value": value,
        }))
        .map_err(|_| "凭据序列化失败".to_string())?;
        atomic_write_private(&path, &body)
    }

    pub(super) fn load(account: &str) -> Result<Option<String>, String> {
        let path = secret_path(account)?;
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("读取凭据文件失败".to_string()),
        };
        let value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| "凭据文件已损坏".to_string())?;
        if value.get("account").and_then(|v| v.as_str()) != Some(account) {
            return Err("凭据文件与账户不匹配".to_string());
        }
        let Some(secret) = value.get("value").and_then(|v| v.as_str()) else {
            return Err("凭据文件已损坏".to_string());
        };
        Ok(Some(secret.to_string()))
    }

    pub(super) fn delete(account: &str) -> Result<(), String> {
        let path = secret_path(account)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err("删除凭据文件失败".to_string()),
        }
    }
}

// ---------------------------------------------------------------- 其它平台

#[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
mod sys {
    pub(super) fn save(_account: &str, _value: &str) -> Result<(), String> {
        Err("当前平台不支持系统凭据存储".to_string())
    }

    pub(super) fn load(_account: &str) -> Result<Option<String>, String> {
        Ok(None)
    }

    pub(super) fn delete(_account: &str) -> Result<(), String> {
        Ok(())
    }
}
