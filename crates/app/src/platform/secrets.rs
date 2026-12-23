//! 云同步凭据存储：只保存连接密钥（S3/WebDAV/自部署），绝不写入图库、日志或连接配置。
//!
//! - Windows：系统「凭据管理器」（`CredWriteW`/`CredReadW`/`CredDeleteW`，通用凭据，
//!   本机持久化；磁盘上由 DPAPI 保护，应用不落明文）；
//! - macOS：系统钥匙串（经 [`super::process::run_capture`] 调用 `security` CLI；
//!   密码以 `-w` 参数传给系统工具，这是该 CLI 的唯一非交互写法，属平台限制，
//!   本模块不记录命令行、不打印密钥）；
//! - Linux / 其它 Unix：`<config_dir>/sync/secret-<hash>.json`，权限收紧到 `0600`
//!   （平台限制：文件权限只防其他用户，不提供系统级密钥链保护）；
//! - 测试可注入 [`InMemorySecretStore`]。
//!
//! 任何错误的文案都不包含凭据值；`Debug` 输出同样脱敏。

use std::fmt;

use fullfold_core::config::edition::Edition;

/// 系统钥匙串中的服务名（macOS `security` CLI 用）。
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
        sys::save(account, value)
    }

    fn load(&self, account: &str) -> Result<Option<String>, String> {
        if account.trim().is_empty() {
            return Ok(None);
        }
        sys::load(account)
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        if account.trim().is_empty() {
            return Ok(());
        }
        sys::delete(account)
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
    use std::time::Duration;

    use super::super::process::{run_capture, CaptureError};

    const TIMEOUT: Duration = Duration::from_secs(10);

    fn run(args: &[&str]) -> Result<(bool, String, String), String> {
        let output = run_capture("security", args, None, TIMEOUT)
            .map_err(|error| match error {
                CaptureError::Timeout(_) => "访问系统钥匙串超时".to_string(),
                _ => "无法访问系统钥匙串".to_string(),
            })?;
        Ok((
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).to_string(),
            String::from_utf8_lossy(&output.stderr).to_string(),
        ))
    }

    fn not_found(stderr: &str) -> bool {
        let lower = stderr.to_ascii_lowercase();
        lower.contains("could not be found") || lower.contains("item not found")
    }

    pub(super) fn save(account: &str, value: &str) -> Result<(), String> {
        // 平台限制：`security add-generic-password` 没有 stdin 传入密码的稳定非交互
        // 方式，只能把值放在 `-w` 参数里交给系统工具；本进程不记录命令、不打印错误
        // 参数。后续里程碑可评估引入钥匙串 FFI 替换该调用。
        let (ok, _stdout, _stderr) = run(&[
            "add-generic-password",
            "-U",
            "-a",
            account,
            "-s",
            super::CLOUD_SECRET_SERVICE,
            "-w",
            value,
        ])?;
        if ok {
            Ok(())
        } else {
            Err("写入系统钥匙串失败，请检查钥匙串访问权限".to_string())
        }
    }

    pub(super) fn load(account: &str) -> Result<Option<String>, String> {
        let (ok, stdout, stderr) = run(&[
            "find-generic-password",
            "-a",
            account,
            "-s",
            super::CLOUD_SECRET_SERVICE,
            "-w",
        ])?;
        if ok {
            let mut value = stdout;
            while value.ends_with(['\n', '\r']) {
                value.pop();
            }
            Ok(Some(value))
        } else if not_found(&stderr) {
            Ok(None)
        } else {
            Err("读取系统钥匙串失败，请检查钥匙串访问权限".to_string())
        }
    }

    pub(super) fn delete(account: &str) -> Result<(), String> {
        let (ok, _stdout, stderr) = run(&[
            "delete-generic-password",
            "-a",
            account,
            "-s",
            super::CLOUD_SECRET_SERVICE,
        ])?;
        if ok || not_found(&stderr) {
            Ok(())
        } else {
            Err("删除系统钥匙串条目失败".to_string())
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
