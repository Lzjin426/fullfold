//! 更新安装执行层：Windows 静默安装助手 + macOS `.dmg` 覆盖安装。
//!
//! 下载与 SHA-256 校验由 `update` 模块完成；这里只负责「把已校验的安装包装上去，
//! 并让新版重新启动」，全程不需要管理员权限、不弹确认框：
//!
//! - **Windows**：当前进程退出前无法替换自己的 exe，所以先把自身复制成临时目录里的
//!   「更新助手」，由助手等待旧进程退出（最多 20s），再以
//!   `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS` 运行一键安装包。
//!   安装器成功后由 `fullfold.iss` 的 `[Run]`（`/FULLFOLD_RESTART=1`）拉起新版；
//!   失败时助手写回结果文件并重启旧版，胶囊据此展示明确原因与「打开安装包位置」。
//! - **macOS**：`hdiutil attach` 只读挂载（不弹 Finder 窗口）→ `ditto` 复制新
//!   `Fullfold.app` 到同卷临时名 → 原子换名替换当前正在运行的 app → detach →
//!   `open -n` 重启。当前安装位置不可写时直接报错并退回手动打开安装包。
//!
//! 待办标记（`update-pending.json`）与结果文件（`update-result.txt`）写入用户配置目录；
//! 新版第一次启动时消费它们：成功静默，失败把原因带回胶囊。开发版使用独立的
//! `fullfold-dev` 目录且不参与更新，不会读写正式版的标记。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt as _;

use crate::settings;
use crate::update;

/// 更新助手参数开关（Windows）。
pub const HELPER_FLAG: &str = "--fullfold-apply-update";
/// 安装器写回结果的命令行参数名（与 `packaging/windows/fullfold.iss` 同步）。
pub const RESULT_PARAM: &str = "FULLFOLD_UPDATE_RESULT";
/// 静默安装完成后拉起新版的命令行参数名（同上）。
pub const RESTART_PARAM: &str = "FULLFOLD_RESTART";
/// Windows：创建无控制台窗口的子进程。
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// ---------- 待办标记与结果 ----------

/// 安装前落盘的待办标记：安装器拉起的新实例靠它识别「这次启动来自自动更新」。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingUpdate {
    pub version: String,
    pub installer: PathBuf,
    pub started_at: u64,
}

impl PendingUpdate {
    pub fn to_json(&self) -> String {
        serde_json::json!({
            "version": self.version,
            "installer": self.installer.to_string_lossy(),
            "started_at": self.started_at,
        })
        .to_string()
    }

    pub fn from_json(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let version = value.get("version")?.as_str()?.trim().to_string();
        let installer = value.get("installer")?.as_str()?.trim().to_string();
        if version.is_empty() || installer.is_empty() {
            return None;
        }
        Some(PendingUpdate {
            version,
            installer: PathBuf::from(installer),
            started_at: value
                .get("started_at")
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
        })
    }
}

/// 下次启动消费待办标记后的结论。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingOutcome {
    Installed { version: String },
    Failed {
        version: String,
        installer: PathBuf,
        message: String,
    },
}

pub fn pending_path() -> Option<PathBuf> {
    Some(settings::config_dir()?.join("update-pending.json"))
}

pub fn result_path() -> Option<PathBuf> {
    Some(settings::config_dir()?.join("update-result.txt"))
}

/// 写入待办标记（覆盖旧值），供安装器拉起的新实例消费。
pub fn write_pending(pending: &PendingUpdate) -> Result<(), String> {
    let path = pending_path().ok_or_else(|| "无法定位设置目录，不能记录更新进度".to_string())?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("创建设置目录失败：{e}"))?;
    }
    fs::write(&path, pending.to_json()).map_err(|e| format!("写入更新标记失败：{e}"))
}

/// 清理待办标记与结果文件（成功消费、取消或失败兜底后调用）。
pub fn clear_pending() {
    if let Some(path) = pending_path() {
        let _ = fs::remove_file(path);
    }
    if let Some(path) = result_path() {
        let _ = fs::remove_file(path);
    }
}

// ---------- 安装结果持久化（失败 / 已下载待手动安装） ----------

/// 一次自动安装失败（落盘，跨会话展示原因并阻止同版本自动重试）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FailedInstall {
    pub version: String,
    pub installer: PathBuf,
    /// Unix 时间戳（秒）。
    pub at: u64,
    pub reason: String,
}

/// 已校验但当前形态不能自动安装的安装包（落盘，避免每次启动重复下载整包）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadyInstall {
    pub version: String,
    pub installer: PathBuf,
}

/// `update-install-state.json` 的两个互斥记录。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstallOutcomeState {
    pub failed: Option<FailedInstall>,
    pub ready: Option<ReadyInstall>,
}

impl InstallOutcomeState {
    pub fn to_json(&self) -> String {
        let failed = self.failed.as_ref().map(|f| {
            serde_json::json!({
                "version": f.version,
                "installer": f.installer.to_string_lossy(),
                "at": f.at,
                "reason": f.reason,
            })
        });
        let ready = self.ready.as_ref().map(|r| {
            serde_json::json!({
                "version": r.version,
                "installer": r.installer.to_string_lossy(),
            })
        });
        serde_json::json!({ "failed": failed, "ready": ready }).to_string()
    }

    pub fn from_json(text: &str) -> Self {
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return Self::default();
        };
        let string_of = |v: &Value, key: &str| {
            v.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let failed = value.get("failed").and_then(|v| {
            let version = string_of(v, "version")?;
            let installer = string_of(v, "installer")?;
            let reason = v
                .get("reason")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_default();
            Some(FailedInstall {
                version,
                installer: PathBuf::from(installer),
                at: v.get("at").and_then(Value::as_u64).unwrap_or(0),
                reason,
            })
        });
        let ready = value.get("ready").and_then(|v| {
            let version = string_of(v, "version")?;
            let installer = string_of(v, "installer")?;
            Some(ReadyInstall {
                version,
                installer: PathBuf::from(installer),
            })
        });
        Self { failed, ready }
    }
}

pub fn install_state_path() -> Option<PathBuf> {
    Some(settings::config_dir()?.join("update-install-state.json"))
}

/// 读取落盘的安装结果；文件缺失或损坏时返回空记录。
pub fn load_install_state() -> InstallOutcomeState {
    install_state_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .map(|text| InstallOutcomeState::from_json(&text))
        .unwrap_or_default()
}

fn save_install_state(state: &InstallOutcomeState) {
    let Some(path) = install_state_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        if fs::create_dir_all(dir).is_err() {
            return;
        }
    }
    let temp = path.with_extension("json.tmp");
    let result = fs::write(&temp, state.to_json()).and_then(|_| fs::rename(&temp, &path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
}

/// 记录一次自动安装失败（覆盖旧的待手动安装记录）。
pub fn record_install_failure(version: &str, installer: &Path, reason: &str) {
    let state = InstallOutcomeState {
        failed: Some(FailedInstall {
            version: version.to_string(),
            installer: installer.to_path_buf(),
            at: update::now_secs(),
            reason: reason.to_string(),
        }),
        ready: None,
    };
    save_install_state(&state);
}

/// 记录「已下载且校验通过，但当前形态需要手动安装」。
pub fn record_ready_install(version: &str, installer: &Path) {
    let state = InstallOutcomeState {
        failed: None,
        ready: Some(ReadyInstall {
            version: version.to_string(),
            installer: installer.to_path_buf(),
        }),
    };
    save_install_state(&state);
}

/// 清空失败 / 待手动安装记录（安装真正开始、成功或发现更新版本时调用）。
pub fn clear_install_state() {
    if let Some(path) = install_state_path() {
        let _ = fs::remove_file(path);
    }
}

/// 安装器 / macOS 安装线程写回成功结果。
pub fn write_result_ok() -> Result<(), String> {
    write_result("ok")
}

/// Windows 更新助手在安装失败后写回退出码，供新实例展示原因。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn write_result_failure(exit_code: i32) -> Result<(), String> {
    write_result(&format!("failed exit={exit_code}"))
}

fn write_result(text: &str) -> Result<(), String> {
    let path = result_path().ok_or_else(|| "无法定位设置目录，不能记录安装结果".to_string())?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("创建设置目录失败：{e}"))?;
    }
    fs::write(&path, text).map_err(|e| format!("写入安装结果失败：{e}"))
}

/// 读取并清理待办标记；返回这次启动应展示的更新结果。
pub fn consume_pending() -> Option<PendingOutcome> {
    let path = pending_path()?;
    let text = fs::read_to_string(&path).ok()?;
    let result = result_path().and_then(|p| fs::read_to_string(p).ok());
    clear_pending();
    PendingUpdate::from_json(&text).map(|pending| classify_pending(pending, result.as_deref()))
}

/// 纯函数：根据结果文件内容判定安装成功 / 失败及原因。
pub fn classify_pending(pending: PendingUpdate, result: Option<&str>) -> PendingOutcome {
    match result.map(str::trim) {
        Some("ok") => PendingOutcome::Installed {
            version: pending.version,
        },
        other => PendingOutcome::Failed {
            version: pending.version,
            installer: pending.installer,
            message: failure_message(other),
        },
    }
}

/// 把结果文件里的失败信息翻译成用户能理解的原因。
pub fn failure_message(result: Option<&str>) -> String {
    let Some(raw) = result.map(str::trim) else {
        return "安装没有完成（可能被系统拦截、文件被占用或安装包已失效）".to_string();
    };
    // 助手启动安装器失败时携带的原始系统错误必须透出，否则用户只能看到泛化文案。
    if let Some(detail) = raw.strip_prefix("failed spawn:") {
        let detail = detail.trim();
        if detail.is_empty() {
            return "无法启动安装程序（可能被系统拦截）".to_string();
        }
        return format!("无法启动安装程序：{detail}");
    }
    let code = raw
        .strip_prefix("failed exit=")
        .and_then(|raw| raw.parse::<i32>().ok());
    match code {
        Some(code) => format!("安装程序返回错误（代码 {code}），可能被系统拦截或文件被占用"),
        None => "安装没有完成（可能被系统拦截、文件被占用或安装包已失效）".to_string(),
    }
}

// ---------- 是否支持自动安装 ----------

/// 自动安装的可行方式；`Unsupported` 携带退回「打开安装包位置」时展示的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoInstallPlan {
    WindowsInstaller,
    MacDmg,
    Unsupported(String),
}

/// Windows：只有 Inno 安装版（exe 同目录有 `unins000.exe`）能原地静默升级；
/// 便携 zip 解压 / 直接运行 target 产物都不该被安装器接管。
#[cfg(target_os = "windows")]
pub fn plan_auto_install(installer: &Path, current_exe: &Path) -> AutoInstallPlan {
    if !installer
        .extension()
        .map(|ext| ext.to_string_lossy().eq_ignore_ascii_case("exe"))
        .unwrap_or(false)
    {
        return AutoInstallPlan::Unsupported(
            "新版本只提供便携压缩包，已下载；请打开安装包位置手动覆盖".to_string(),
        );
    }
    if !windows_is_installed_copy(current_exe) {
        return AutoInstallPlan::Unsupported(
            "当前运行位置不是安装版（可能是便携版），已下载安装包，请手动完成安装".to_string(),
        );
    }
    AutoInstallPlan::WindowsInstaller
}

#[cfg(target_os = "windows")]
pub fn windows_is_installed_copy(current_exe: &Path) -> bool {
    current_exe
        .parent()
        .map(|dir| dir.join("unins000.exe").is_file())
        .unwrap_or(false)
}

/// macOS：`.dmg` 且当前进程运行在 `.app` 包内才可自动覆盖安装。
#[cfg(target_os = "macos")]
pub fn plan_auto_install(installer: &Path, current_exe: &Path) -> AutoInstallPlan {
    if !installer
        .extension()
        .map(|ext| ext.to_string_lossy().eq_ignore_ascii_case("dmg"))
        .unwrap_or(false)
    {
        return AutoInstallPlan::Unsupported(
            "新版本安装包不是 .dmg，已下载；请打开安装包位置手动完成安装".to_string(),
        );
    }
    if app_bundle_from_exe(current_exe).is_none() {
        return AutoInstallPlan::Unsupported(
            "当前运行位置不是 .app 安装包，已下载安装包，请手动完成安装".to_string(),
        );
    }
    AutoInstallPlan::MacDmg
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn plan_auto_install(_installer: &Path, _current_exe: &Path) -> AutoInstallPlan {
    AutoInstallPlan::Unsupported("当前平台暂不支持静默安装，请打开安装包位置手动更新".to_string())
}

// ---------- Windows：安装命令与更新助手 ----------

/// Inno Setup 静默安装参数（纯函数，便于单测参数与引号）。
///
/// `CloseApplications` / `ForceCloseApplications` 让安装器在静默模式下直接关闭仍占用
/// 旧文件的进程；`FULLFOLD_RESTART=1` 让 `[Run]` 在安装完成后拉起新版；
/// `FULLFOLD_UPDATE_RESULT` 由安装脚本在 `ssPostInstall` 写入 `ok`，作为成功凭据。
pub fn windows_installer_command_line(install_dir: &Path, result: &Path, log: &Path) -> String {
    format!(
        "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /FORCECLOSEAPPLICATIONS \
         /{RESTART_PARAM}=1 /{RESULT_PARAM}=\"{}\" /LOG=\"{}\" /DIR=\"{}\"",
        result.display(),
        log.display(),
        install_dir.display()
    )
}

/// 更新助手需要的全部输入。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HelperJob {
    pub installer: PathBuf,
    pub install_dir: PathBuf,
    pub result: PathBuf,
    pub log: PathBuf,
    pub relaunch: PathBuf,
    pub parent_pid: u32,
}

pub fn windows_helper_args(job: &HelperJob) -> Vec<String> {
    vec![
        HELPER_FLAG.to_string(),
        "--installer".to_string(),
        job.installer.display().to_string(),
        "--install-dir".to_string(),
        job.install_dir.display().to_string(),
        "--result".to_string(),
        job.result.display().to_string(),
        "--log".to_string(),
        job.log.display().to_string(),
        "--relaunch".to_string(),
        job.relaunch.display().to_string(),
        "--wait-pid".to_string(),
        job.parent_pid.to_string(),
    ]
}

/// 解析助手参数。接受两种形态：纯参数列表（单测直接构造）与完整进程 argv
/// （首项是 exe 路径）；不是助手调用返回 `None`，缺少必填项也返回 `None`。
pub fn parse_helper_args(argv: &[String]) -> Option<HelperJob> {
    let args = if argv.first().map(String::as_str) == Some(HELPER_FLAG) {
        argv
    } else if argv.get(1).map(String::as_str) == Some(HELPER_FLAG) {
        &argv[1..]
    } else {
        return None;
    };
    let mut installer = None;
    let mut install_dir = None;
    let mut result = None;
    let mut log = None;
    let mut relaunch = None;
    let mut parent_pid = None;
    for pair in args[1..].chunks_exact(2) {
        match pair[0].as_str() {
            "--installer" => installer = Some(PathBuf::from(&pair[1])),
            "--install-dir" => install_dir = Some(PathBuf::from(&pair[1])),
            "--result" => result = Some(PathBuf::from(&pair[1])),
            "--log" => log = Some(PathBuf::from(&pair[1])),
            "--relaunch" => relaunch = Some(PathBuf::from(&pair[1])),
            "--wait-pid" => parent_pid = pair[1].parse::<u32>().ok(),
            _ => {}
        }
    }
    Some(HelperJob {
        installer: installer?,
        install_dir: install_dir?,
        result: result?,
        log: log?,
        relaunch: relaunch?,
        parent_pid: parent_pid?,
    })
}

/// `main()` 最前面调用：命中助手参数时直接执行安装并返回退出码（不初始化界面）。
pub fn windows_helper_entry() -> Option<i32> {
    #[cfg(target_os = "windows")]
    {
        let args: Vec<String> = std::env::args().collect();
        let job = parse_helper_args(&args)?;
        Some(run_windows_helper(&job))
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

#[cfg(target_os = "windows")]
fn helper_log_path(log: &Path) -> PathBuf {
    log.with_file_name("update-helper.log")
}

#[cfg(target_os = "windows")]
fn append_helper_log(log: &Path, line: &str) {
    use std::io::Write as _;
    let path = helper_log_path(log);
    let _ = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| writeln!(file, "{line}"));
}

/// 等待旧进程退出；打不开句柄（进程已退出）或超时都继续执行，安装器自身还有
/// `CloseApplications` 兜底。
#[cfg(target_os = "windows")]
fn wait_for_process_exit(pid: u32, timeout_ms: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(handle, timeout_ms);
            let _ = CloseHandle(handle);
        }
    }
}

/// 安装器退出码是成功的权威判据。
///
/// 安装器在 `ssPostInstall` 写 `ok` 后立刻由 `[Run]` 拉起新版，新版首启就会消费
/// 结果文件——更新助手稍后再读时文件可能已被删除，因此不能用「结果文件缺失」
/// 判断失败，只能看安装器自己的退出码。
pub fn installer_succeeded(exit_code: i32) -> bool {
    exit_code == 0
}

/// 更新助手主流程：等旧进程退出 → 静默安装 → 成功后退出（安装器已拉起新版），
/// 失败则写回原因并重启旧版，让胶囊展示失败原因与手动兜底。
#[cfg(target_os = "windows")]
pub fn run_windows_helper(job: &HelperJob) -> i32 {
    append_helper_log(
        &job.log,
        &format!(
            "helper start pid={} parent={} installer={}",
            std::process::id(),
            job.parent_pid,
            job.installer.display()
        ),
    );
    wait_for_process_exit(job.parent_pid, 20_000);
    append_helper_log(&job.log, "parent exited; running installer");
    let command_line = windows_installer_command_line(&job.install_dir, &job.result, &job.log);
    let status = Command::new(&job.installer)
        .raw_arg(&command_line)
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    let exit_code = match status {
        Ok(status) => status.code().unwrap_or(-1),
        Err(error) => {
            append_helper_log(&job.log, &format!("spawn installer failed: {error}"));
            let _ = write_result(&format!("failed spawn: {error}"));
            let _ = Command::new(&job.relaunch).spawn();
            return 2;
        }
    };
    let installed = installer_succeeded(exit_code);
    if installed {
        append_helper_log(&job.log, &format!("install ok (setup exit {exit_code})"));
        return 0;
    }
    let _ = write_result_failure(exit_code);
    append_helper_log(
        &job.log,
        &format!("install failed (setup exit {exit_code}); relaunching previous app"),
    );
    let _ = Command::new(&job.relaunch).spawn();
    1
}

/// 非 Windows 平台的兜底实现：`main.rs` 对 `start_windows_install` 的调用是无条件的，
/// 而真正的安装助手只在 Windows 上存在；这里返回说明性错误，保证 macOS / Linux 可编译。
/// 非 Windows 平台不会走到这里：`plan_auto_install` 只在 Windows 返回 `WindowsInstaller`。
#[cfg(not(target_os = "windows"))]
pub fn start_windows_install(_version: &str, _installer: &Path) -> Result<(), String> {
    Err("当前平台不支持 Windows 安装器".to_string())
}

/// 把当前可执行文件复制成临时目录里的更新助手并启动；返回后调用方应展示
/// 「即将重启」并退出主进程，让安装器可以替换文件。
#[cfg(target_os = "windows")]
pub fn start_windows_install(version: &str, installer: &Path) -> Result<(), String> {
    let current_exe =
        std::env::current_exe().map_err(|e| format!("无法定位当前可执行文件：{e}"))?;
    let install_dir = current_exe
        .parent()
        .ok_or_else(|| "无法定位当前安装目录".to_string())?
        .to_path_buf();
    let dir = update::download_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("准备更新目录失败：{e}"))?;
    cleanup_old_helpers(&dir);
    let helper = dir.join(format!("fullfold-update-helper-{}.exe", std::process::id()));
    fs::copy(&current_exe, &helper).map_err(|e| format!("准备更新助手失败：{e}"))?;
    let result = result_path().ok_or_else(|| "无法定位设置目录，不能记录安装结果".to_string())?;
    let _ = fs::remove_file(&result);
    let pending = PendingUpdate {
        version: version.to_string(),
        installer: installer.to_path_buf(),
        started_at: update::now_secs(),
    };
    write_pending(&pending)?;
    let job = HelperJob {
        installer: installer.to_path_buf(),
        install_dir,
        result,
        log: dir.join("update-install.log"),
        relaunch: current_exe,
        parent_pid: std::process::id(),
    };
    let spawned = Command::new(&helper)
        .args(windows_helper_args(&job))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    if let Err(error) = spawned {
        clear_pending();
        return Err(format!("启动更新助手失败：{error}"));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn cleanup_old_helpers(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("fullfold-update-helper-") && name.ends_with(".exe") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

// ---------- macOS：dmg 挂载、复制、换名与重启 ----------

/// macOS 自动安装的完整路径规划（纯函数，命令构造可在任意平台单测）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MacInstallPlan {
    pub dmg: PathBuf,
    pub mount_point: PathBuf,
    pub app_bundle: PathBuf,
    pub staged_app: PathBuf,
    pub new_app: PathBuf,
    pub old_app: PathBuf,
}

/// 从 `…/Fullfold.app/Contents/MacOS/fullfold` 反推 app 包路径。
pub fn app_bundle_from_exe(exe: &Path) -> Option<PathBuf> {
    if exe.file_name()?.to_str()? != "fullfold" {
        return None;
    }
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    if macos.file_name()?.to_str()? != "MacOS"
        || contents.file_name()?.to_str()? != "Contents"
        || !bundle
            .extension()?
            .to_str()?
            .eq_ignore_ascii_case("app")
    {
        return None;
    }
    Some(bundle.to_path_buf())
}

fn sibling_with_suffix(bundle: &Path, suffix: &str) -> PathBuf {
    let name = bundle
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    let mut new_name = name;
    new_name.push(suffix);
    bundle.with_file_name(new_name)
}

pub fn mac_install_plan(
    dmg: &Path,
    current_exe: &Path,
    mount_root: &Path,
    pid: u32,
) -> Result<MacInstallPlan, String> {
    if !dmg
        .extension()
        .map(|ext| ext.to_string_lossy().eq_ignore_ascii_case("dmg"))
        .unwrap_or(false)
    {
        return Err("新版本安装包不是 .dmg，无法自动安装".to_string());
    }
    let app_bundle = app_bundle_from_exe(current_exe)
        .ok_or_else(|| "当前运行位置不是 .app 安装包，无法自动安装".to_string())?;
    let bundle_name = app_bundle
        .file_name()
        .ok_or_else(|| "无法识别应用包名称".to_string())?
        .to_os_string();
    let mount_point = mount_root.join(format!("fullfold-dmg-{pid}"));
    let staged_app = mount_point.join(&bundle_name);
    let new_app = sibling_with_suffix(&app_bundle, &format!(".new-{pid}"));
    let old_app = sibling_with_suffix(&app_bundle, &format!(".old-{pid}"));
    Ok(MacInstallPlan {
        dmg: dmg.to_path_buf(),
        mount_point,
        app_bundle,
        staged_app,
        new_app,
        old_app,
    })
}

pub fn mac_attach_args(plan: &MacInstallPlan) -> Vec<String> {
    vec![
        "attach".to_string(),
        "-nobrowse".to_string(),
        "-readonly".to_string(),
        "-noautoopen".to_string(),
        "-mountpoint".to_string(),
        plan.mount_point.display().to_string(),
        plan.dmg.display().to_string(),
    ]
}

pub fn mac_ditto_args(plan: &MacInstallPlan) -> Vec<String> {
    vec![
        plan.staged_app.display().to_string(),
        plan.new_app.display().to_string(),
    ]
}

pub fn mac_detach_args(plan: &MacInstallPlan) -> Vec<String> {
    vec!["detach".to_string(), plan.mount_point.display().to_string()]
}

/// `/bin/sh -c` 的脚本：等旧进程退出（「即将重启」节拍 1.6s 后退出）再启动新版，
/// 避免两个实例短暂并存。
pub fn mac_relaunch_shell_command(app: &Path) -> String {
    format!(
        "sleep 2; open -n {}",
        shell_single_quote(&app.display().to_string())
    )
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// macOS：可写性预检 + 写待办标记；真正的挂载安装由 `run_mac_install` 在后台线程执行。
/// （命令构造与执行函数在所有平台编译，便于 Windows 上跑 macOS 命令级单测。）
pub fn start_mac_install(version: &str, installer: &Path) -> Result<MacInstallPlan, String> {
    let current_exe =
        std::env::current_exe().map_err(|e| format!("无法定位当前可执行文件：{e}"))?;
    let plan = mac_install_plan(
        installer,
        &current_exe,
        &update::download_dir(),
        std::process::id(),
    )?;
    let parent = plan
        .app_bundle
        .parent()
        .ok_or_else(|| "无法定位应用安装目录".to_string())?;
    let probe = parent.join(format!(".fullfold-update-probe-{}", std::process::id()));
    fs::write(&probe, b"probe").map_err(|e| {
        format!("当前安装位置不可写（{e}），已保留安装包；请打开安装包位置手动完成安装")
    })?;
    let _ = fs::remove_file(&probe);
    let _ = fs::create_dir_all(&plan.mount_point);
    let result = result_path().ok_or_else(|| "无法定位设置目录，不能记录安装结果".to_string())?;
    let _ = fs::remove_file(result);
    write_pending(&PendingUpdate {
        version: version.to_string(),
        installer: installer.to_path_buf(),
        started_at: update::now_secs(),
    })?;
    Ok(plan)
}

/// macOS：挂载 dmg → 复制新 app → 原子换名替换当前 app → detach → 写成功结果。
pub fn run_mac_install(plan: &MacInstallPlan) -> Result<(), String> {
    let attach = Command::new("hdiutil")
        .args(mac_attach_args(plan))
        .output()
        .map_err(|e| format!("无法执行 hdiutil：{e}"))?;
    if !attach.status.success() {
        return Err(format!(
            "挂载安装包失败：{}",
            String::from_utf8_lossy(&attach.stderr).trim()
        ));
    }
    let install = (|| -> Result<(), String> {
        if !plan.staged_app.is_dir() {
            return Err(format!(
                "安装包内没有 {}，已取消安装",
                plan.staged_app.display()
            ));
        }
        let ditto = Command::new("ditto")
            .args(mac_ditto_args(plan))
            .output()
            .map_err(|e| format!("无法执行 ditto：{e}"))?;
        if !ditto.status.success() {
            return Err(format!(
                "复制新版本失败（{}），请打开安装包位置手动完成安装",
                String::from_utf8_lossy(&ditto.stderr).trim()
            ));
        }
        fs::rename(&plan.app_bundle, &plan.old_app)
            .map_err(|e| format!("替换应用失败（{e}），请打开安装包位置手动完成安装"))?;
        if let Err(error) = fs::rename(&plan.new_app, &plan.app_bundle) {
            // 新包没换成，先把旧包放回原位，保证应用仍可启动。
            let _ = fs::rename(&plan.old_app, &plan.app_bundle);
            let _ = fs::remove_dir_all(&plan.new_app);
            return Err(format!(
                "替换应用失败（{error}），已保留旧版本；请打开安装包位置手动完成安装"
            ));
        }
        Ok(())
    })();
    let _ = Command::new("hdiutil")
        .args(mac_detach_args(plan))
        .status();
    let _ = fs::remove_dir_all(&plan.mount_point);
    match install {
        Ok(()) => {
            let _ = fs::remove_dir_all(&plan.old_app);
            // 结果写不进去时清掉待办，避免下次启动误报失败。
            if write_result_ok().is_err() {
                clear_pending();
            }
            Ok(())
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&plan.new_app);
            Err(error)
        }
    }
}

/// macOS：延迟 1s 后由 LaunchServices 启动新版（旧进程随后退出）。
pub fn spawn_mac_relaunch(app: &Path) {
    let _ = Command::new("/bin/sh")
        .args(["-c", &mac_relaunch_shell_command(app)])
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> HelperJob {
        HelperJob {
            installer: PathBuf::from("C:/Users/alice/AppData/Local/Temp/fullfold-updates/Fullfold-v9.9.9-windows-x64-setup.exe"),
            install_dir: PathBuf::from("C:/Users/alice/AppData/Local/Programs/Fullfold"),
            result: PathBuf::from("C:/Users/alice/AppData/Roaming/fullfold/update-result.txt"),
            log: PathBuf::from("C:/Users/alice/AppData/Local/Temp/fullfold-updates/update-install.log"),
            relaunch: PathBuf::from("C:/Users/alice/AppData/Local/Programs/Fullfold/Fullfold.exe"),
            parent_pid: 4242,
        }
    }

    #[test]
    fn windows_install_args_are_silent_and_carry_result_and_restart() {
        let line = windows_installer_command_line(
            Path::new("C:/Users/alice/AppData/Local/Programs/Fullfold"),
            Path::new("C:/Users/alice/AppData/Roaming/fullfold/update-result.txt"),
            Path::new("C:/Users/alice/AppData/Local/Temp/fullfold-updates/update-install.log"),
        );
        for flag in [
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/CLOSEAPPLICATIONS",
            "/FORCECLOSEAPPLICATIONS",
            "/FULLFOLD_RESTART=1",
        ] {
            assert!(line.contains(flag), "缺少安装参数 {flag}：{line}");
        }
        assert!(
            line.contains(
                "/FULLFOLD_UPDATE_RESULT=\"C:/Users/alice/AppData/Roaming/fullfold/update-result.txt\""
            ),
            "{line}"
        );
        assert!(
            line.contains("/DIR=\"C:/Users/alice/AppData/Local/Programs/Fullfold\""),
            "{line}"
        );
        // 参数里不出现管理员相关开关：安装器本身 PrivilegesRequired=lowest。
        assert!(!line.contains("/ALLUSERS"));
        assert!(!line.contains("runas"));
    }

    #[test]
    fn installer_exit_code_is_the_only_success_signal() {
        // 新版实例可能先于助手消费结果文件，助手只能用安装器退出码判断成功。
        assert!(installer_succeeded(0));
        assert!(!installer_succeeded(1));
        assert!(!installer_succeeded(-1));
        assert!(!installer_succeeded(1603));
    }

    #[test]
    fn helper_args_roundtrip() {
        let job = job();
        let args = windows_helper_args(&job);
        assert_eq!(args.first().map(String::as_str), Some(HELPER_FLAG));
        assert_eq!(parse_helper_args(&args), Some(job.clone()));
        // 真实进程 argv 首项是 exe 路径，同样必须被识别（否则助手会退化成第二个 GUI）。
        let mut argv = vec!["C:/Users/alice/AppData/Local/Temp/fullfold-update-helper-1.exe".to_string()];
        argv.extend(args.iter().cloned());
        assert_eq!(parse_helper_args(&argv), Some(job));
        // 非助手调用（普通启动）必须返回 None，避免误进安装分支。
        assert_eq!(parse_helper_args(&["fullfold".to_string()]), None);
        // 缺参数视为无效。
        let mut broken = args.clone();
        broken.truncate(broken.len() - 1);
        assert_eq!(parse_helper_args(&broken), None);
    }

    #[test]
    fn pending_marker_roundtrip_and_classification() {
        let pending = PendingUpdate {
            version: "0.0.4".to_string(),
            installer: PathBuf::from("C:/Users/alice/AppData/Local/Temp/Fullfold-v0.0.4-windows-x64-setup.exe"),
            started_at: 1_800_000_000,
        };
        let text = pending.to_json();
        assert_eq!(PendingUpdate::from_json(&text), Some(pending.clone()));

        assert_eq!(
            classify_pending(pending.clone(), Some("ok")),
            PendingOutcome::Installed {
                version: "0.0.4".to_string()
            }
        );
        let failed = classify_pending(pending.clone(), Some("failed exit=5"));
        match failed {
            PendingOutcome::Failed { message, .. } => {
                assert!(message.contains("代码 5"), "{message}");
                assert!(message.contains("拦截"), "{message}");
            }
            other => panic!("应为安装失败：{other:?}"),
        }
        // 没有结果文件（安装器被强杀 / 被杀软拦截）同样按失败处理，并保留兜底路径。
        let missing = classify_pending(pending.clone(), None);
        match missing {
            PendingOutcome::Failed {
                installer, message, ..
            } => {
                assert!(installer.ends_with("Fullfold-v0.0.4-windows-x64-setup.exe"));
                assert!(message.contains("安装没有完成"), "{message}");
            }
            other => panic!("应为安装失败：{other:?}"),
        }
        // 启动安装器失败：必须把原始系统错误透出，而不是只剩泛化文案。
        assert_eq!(
            failure_message(Some("failed spawn: access denied")),
            "无法启动安装程序：access denied"
        );
        assert_eq!(
            failure_message(Some("failed spawn:")),
            "无法启动安装程序（可能被系统拦截）"
        );
    }

    #[test]
    fn install_outcome_state_roundtrips_and_blocks_versions() {
        let state = InstallOutcomeState {
            failed: Some(FailedInstall {
                version: "0.0.4".to_string(),
                installer: PathBuf::from("C:/Users/alice/AppData/Local/Temp/fullfold-updates/Fullfold-v0.0.4-windows-x64-setup.exe"),
                at: 1_800_000_000,
                reason: "无法启动安装程序：access denied".to_string(),
            }),
            ready: None,
        };
        let parsed = InstallOutcomeState::from_json(&state.to_json());
        assert_eq!(parsed, state);
        assert_eq!(parsed.failed.as_ref().map(|f| f.version.as_str()), Some("0.0.4"));
        // 损坏文件按空记录处理，不阻塞启动。
        assert_eq!(InstallOutcomeState::from_json("not json"), InstallOutcomeState::default());
        assert!(InstallOutcomeState::default().failed.is_none());

        let ready = InstallOutcomeState {
            failed: None,
            ready: Some(ReadyInstall {
                version: "0.0.5".to_string(),
                installer: PathBuf::from("C:/Users/alice/AppData/Local/Temp/fullfold-updates/Fullfold-v0.0.5-windows-x64.zip"),
            }),
        };
        assert_eq!(InstallOutcomeState::from_json(&ready.to_json()), ready);
        assert_eq!(ready.ready.as_ref().map(|r| r.version.as_str()), Some("0.0.5"));
        // 缺字段 / 空版本视为无效记录。
        assert_eq!(
            InstallOutcomeState::from_json(r#"{"failed":{"version":"  ","installer":"x"}}"#),
            InstallOutcomeState::default()
        );
    }

    #[test]
    fn mac_plan_requires_app_bundle_and_builds_safe_commands() {
        let exe = Path::new("/Applications/Fullfold.app/Contents/MacOS/fullfold");
        let plan = mac_install_plan(
            Path::new("/tmp/fullfold-updates/Fullfold-v0.0.4-macos-arm64.dmg"),
            exe,
            Path::new("/tmp/fullfold-updates"),
            4242,
        )
        .expect("app 包内运行应可生成安装计划");
        assert_eq!(
            plan.app_bundle,
            PathBuf::from("/Applications/Fullfold.app")
        );
        assert_eq!(
            plan.staged_app,
            PathBuf::from("/tmp/fullfold-updates/fullfold-dmg-4242/Fullfold.app")
        );
        assert_eq!(
            plan.new_app,
            PathBuf::from("/Applications/Fullfold.app.new-4242")
        );
        assert_eq!(
            plan.old_app,
            PathBuf::from("/Applications/Fullfold.app.old-4242")
        );
        // 命令参数按当前平台的路径分隔符展示；用同一组 Path 运算构造期望值，
        // 保证 Windows 上跑 macOS 命令单测时不因 `/` 与 `\` 的显示差异误报。
        let mount_display = plan.mount_point.display().to_string();
        let dmg_display = plan.dmg.display().to_string();
        assert_eq!(
            mac_attach_args(&plan),
            vec![
                "attach",
                "-nobrowse",
                "-readonly",
                "-noautoopen",
                "-mountpoint",
                mount_display.as_str(),
                dmg_display.as_str(),
            ]
        );
        assert_eq!(
            mac_ditto_args(&plan),
            vec![
                plan.staged_app.display().to_string(),
                plan.new_app.display().to_string(),
            ]
        );
        assert_eq!(
            mac_detach_args(&plan),
            vec!["detach", mount_display.as_str()]
        );
        let relaunch = mac_relaunch_shell_command(&plan.app_bundle);
        assert_eq!(
            relaunch,
            "sleep 2; open -n '/Applications/Fullfold.app'"
        );

        // 不在 .app 里（cargo run / target/debug/fullfold）：只能退回手动安装。
        assert!(mac_install_plan(
            Path::new("/tmp/update.dmg"),
            Path::new("/Users/alice/fullfold/target/debug/fullfold"),
            Path::new("/tmp/fullfold-updates"),
            1,
        )
        .is_err());
        // 非 dmg 资产同样拒绝自动安装。
        assert!(mac_install_plan(
            Path::new("/tmp/update.zip"),
            exe,
            Path::new("/tmp/fullfold-updates"),
            1,
        )
        .is_err());
        assert_eq!(app_bundle_from_exe(exe), Some(PathBuf::from("/Applications/Fullfold.app")));
        assert_eq!(
            app_bundle_from_exe(Path::new("/Applications/Fullfold.app/Contents/MacOS/fullfold-cli")),
            None
        );
    }

    #[test]
    fn mac_relaunch_shell_quote_handles_apostrophes() {
        let app = Path::new("/Users/alice/O'Brien Apps/Fullfold.app");
        let command = mac_relaunch_shell_command(app);
        assert_eq!(
            command,
            "sleep 2; open -n '/Users/alice/O'\\''Brien Apps/Fullfold.app'"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn installed_copy_detection_requires_inno_uninstaller() {
        let dir = std::env::temp_dir().join(format!(
            "fullfold_installer_detect_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Fullfold.exe");
        fs::write(&exe, b"fake").unwrap();
        // 便携目录没有 unins000.exe：不能自动安装。
        assert!(!windows_is_installed_copy(&exe));
        assert_eq!(
            plan_auto_install(
                Path::new("C:/Users/alice/AppData/Local/Temp/Fullfold-v9.9.9-windows-x64-setup.exe"),
                &exe
            ),
            AutoInstallPlan::Unsupported(
                "当前运行位置不是安装版（可能是便携版），已下载安装包，请手动完成安装".to_string()
            )
        );
        fs::write(dir.join("unins000.exe"), b"fake").unwrap();
        assert!(windows_is_installed_copy(&exe));
        assert_eq!(
            plan_auto_install(
                Path::new("C:/Users/alice/AppData/Local/Temp/Fullfold-v9.9.9-windows-x64-setup.exe"),
                &exe
            ),
            AutoInstallPlan::WindowsInstaller
        );
        // zip 便携包即便在安装目录里也不自动执行。
        assert!(matches!(
            plan_auto_install(
                Path::new("C:/Users/alice/AppData/Local/Temp/Fullfold-v9.9.9-windows-x64.zip"),
                &exe
            ),
            AutoInstallPlan::Unsupported(_)
        ));
        let _ = fs::remove_dir_all(&dir);
    }
}
