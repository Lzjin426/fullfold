//! macOS update installation planning and execution.

use std::io;
use std::time::Duration;

use super::*;

// ---------- macOS：dmg 挂载、复制、换名与重启 ----------

/// macOS 安装子进程超时：避免卡住的 hdiutil / ditto 让安装线程永不返回。
const MAC_ATTACH_TIMEOUT: Duration = Duration::from_secs(30);
const MAC_DITTO_TIMEOUT: Duration = Duration::from_secs(180);
const MAC_DETACH_TIMEOUT: Duration = Duration::from_secs(20);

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
        return Err(crate::i18n::t("新版本安装包不是 .dmg，无法自动安装").to_string());
    }
    let app_bundle = app_bundle_from_exe(current_exe)
        .ok_or_else(|| crate::i18n::t("当前运行位置不是 .app 安装包，无法自动安装").to_string())?;
    let bundle_name = app_bundle
        .file_name()
        .ok_or_else(|| crate::i18n::t("无法识别应用包名称").to_string())?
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

/// `/bin/sh -c` 的脚本：必须等旧进程真正退出后再启动新版，彻底避免双实例。
pub fn mac_relaunch_shell_command(app: &Path, old_pid: u32) -> String {
    format!(
        "while kill -0 {old_pid} 2>/dev/null; do sleep 0.1; done; open -n {}",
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
        std::env::current_exe().map_err(|e| crate::i18n::tf("无法定位当前可执行文件：{e}", &[("e", format!("{}", e))]))?;
    let plan = mac_install_plan(
        installer,
        &current_exe,
        &update::download_dir(),
        std::process::id(),
    )?;
    let parent = plan
        .app_bundle
        .parent()
        .ok_or_else(|| crate::i18n::t("无法定位应用安装目录").to_string())?;
    let probe = parent.join(format!(".fullfold-update-probe-{}", std::process::id()));
    fs::write(&probe, b"probe").map_err(|_| {
        crate::i18n::t("当前安装位置不可写，已保留安装包；请打开安装包位置手动完成更新").to_string()
    })?;
    let _ = fs::remove_file(&probe);
    let _ = fs::create_dir_all(&plan.mount_point);
    let result = result_path().ok_or_else(|| crate::i18n::t("无法定位设置目录，不能记录安装结果").to_string())?;
    let _ = fs::remove_file(result);
    write_pending(&PendingUpdate {
        version: version.to_string(),
        installer: installer.to_path_buf(),
        started_at: update::now_secs(),
    })?;
    Ok(plan)
}

/// macOS 换名阶段失败分类：决定调用方是否可安全清理 `new_app`。
#[derive(Debug)]
pub enum MacSwapFailure {
    /// 第一次换名（当前 app → old_app）失败：旧包未动，`new_app` 可安全清理。
    FirstRename { error: io::Error },
    /// 第二次换名（new_app → app）失败，但旧包已回滚回原位：`new_app` 可安全清理。
    RolledBack { swap_error: io::Error },
    /// 第二次换名失败且旧包回滚也失败：绝不能删除 `new_app` 或 `old_app`。
    RollbackFailed {
        swap_error: io::Error,
        rollback_error: io::Error,
    },
}

impl MacSwapFailure {
    /// 是否允许清理 `new_app`（只有未发生换名或已确认旧包回位时为真）。
    pub fn may_remove_new_app(&self) -> bool {
        !matches!(self, Self::RollbackFailed { .. })
    }

    /// 面向用户的失败文案：保留真实 OS 错误；回滚失败时给出两边真实路径。
    pub fn user_message(&self, plan: &MacInstallPlan) -> String {
        match self {
            Self::FirstRename { error } => crate::i18n::tf("替换应用失败：{error}；请打开安装包位置手动完成更新", &[("error", format!("{error}"))]),
            Self::RolledBack { swap_error } => crate::i18n::tf("替换应用失败，已恢复旧版本：{error}；请打开安装包位置手动完成更新", &[("error", format!("{swap_error}"))]),
            Self::RollbackFailed {
                swap_error,
                rollback_error,
            } => crate::i18n::tf(
                "替换应用失败且自动恢复旧版本也失败：换包={swap}，回滚={rollback}；旧版本在 {old}，新版本在 {new}，请手动恢复",
                &[
                    ("swap", format!("{swap_error}")),
                    ("rollback", format!("{rollback_error}")),
                    ("old", plan.old_app.display().to_string()),
                    ("new", plan.new_app.display().to_string()),
                ],
            ),
        }
    }
}

fn remove_dir_best_effort(path: &Path, remove_dir: &mut impl FnMut(&Path) -> io::Result<()>) {
    if let Err(error) = remove_dir(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        crate::logging::line(
            "warn",
            &format!("mac update: failed to remove {}: {error}", path.display()),
        );
    }
}

/// 执行 `.app` 原子换名；仅在确认旧包未动或已回滚回位时才删除 `new_app`。
///
/// `rename` / `remove_dir` 可注入，便于跨平台单测覆盖成功、首次失败、回滚成功与回滚失败。
pub fn swap_mac_bundles_with<R, D>(
    plan: &MacInstallPlan,
    mut rename: R,
    mut remove_dir: D,
) -> Result<(), MacSwapFailure>
where
    R: FnMut(&Path, &Path) -> io::Result<()>,
    D: FnMut(&Path) -> io::Result<()>,
{
    if let Err(error) = rename(&plan.app_bundle, &plan.old_app) {
        // 第一次换名失败：旧包未动，new_app 可安全清理；错误保留真实 OS 原因。
        remove_dir_best_effort(&plan.new_app, &mut remove_dir);
        return Err(MacSwapFailure::FirstRename { error });
    }
    if let Err(swap_error) = rename(&plan.new_app, &plan.app_bundle) {
        // 新包没换成：立即把旧包放回原位，保证应用仍可启动。
        return match rename(&plan.old_app, &plan.app_bundle) {
            Ok(()) => {
                // 只有确认旧包已回位，才允许删除 new_app。
                remove_dir_best_effort(&plan.new_app, &mut remove_dir);
                Err(MacSwapFailure::RolledBack { swap_error })
            }
            Err(rollback_error) => {
                // 回滚也失败：绝不删除 new_app / old_app，把两边真实路径交给用户。
                crate::logging::line(
                    "ERROR",
                    &format!(
                        "mac update: failed to restore {} from {}: {rollback_error}",
                        plan.app_bundle.display(),
                        plan.old_app.display()
                    ),
                );
                Err(MacSwapFailure::RollbackFailed {
                    swap_error,
                    rollback_error,
                })
            }
        };
    }
    // 新包已就位：旧包可删除；删除失败只记日志，不影响安装成功结论。
    remove_dir_best_effort(&plan.old_app, &mut remove_dir);
    Ok(())
}

struct MacInstallError {
    message: String,
    /// 是否由外层清理 new_app：换名前失败为 true；换名阶段由 swap_mac_bundles_with 自行判定。
    remove_new_app: bool,
}

impl MacInstallError {
    fn needs_new_app_cleanup(message: String) -> Self {
        Self {
            message,
            remove_new_app: true,
        }
    }

    fn swap_handled_cleanup(message: String) -> Self {
        Self {
            message,
            remove_new_app: false,
        }
    }
}

fn run_mac_tool(
    program: &str,
    args: &[String],
    timeout: Duration,
) -> Result<process::CapturedOutput, process::CaptureError> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    process::run_capture(program, &args, None, timeout)
}

fn capture_error_summary(error: &process::CaptureError) -> String {
    match error {
        process::CaptureError::Spawn(error) => format!("spawn failed: {error}"),
        process::CaptureError::Timeout(timeout) => {
            format!("timed out after {}s", timeout.as_secs())
        }
        process::CaptureError::Wait(error) => format!("wait failed: {error}"),
    }
}

fn remove_dir_logged(path: &Path, label: &str) {
    if let Err(error) = fs::remove_dir_all(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        crate::logging::line(
            "warn",
            &format!("mac update: failed to remove {label} {}: {error}", path.display()),
        );
    }
}

fn attach_mac_image(plan: &MacInstallPlan) -> Result<(), String> {
    let attach = match run_mac_tool("hdiutil", &mac_attach_args(plan), MAC_ATTACH_TIMEOUT) {
        Ok(output) => output,
        Err(error) => {
            crate::logging::line(
                "warn",
                &format!(
                    "mac update: hdiutil attach failed: {}",
                    capture_error_summary(&error)
                ),
            );
            let message = match error {
                process::CaptureError::Timeout(_) => crate::i18n::t("无法打开更新包（超时），请打开安装包位置手动完成更新"),
                _ => crate::i18n::t("无法打开更新包，请打开安装包位置手动完成更新"),
            };
            return Err(message.to_string());
        }
    };
    if !attach.status.success() {
        crate::logging::line(
            "warn",
            &format!("mac update: hdiutil attach exited with {}", attach.status),
        );
        return Err(crate::i18n::t("无法打开更新包（可能已损坏），请打开安装包位置手动完成更新").to_string());
    }
    Ok(())
}

fn detach_and_cleanup_mount(plan: &MacInstallPlan) {
    match run_mac_tool("hdiutil", &mac_detach_args(plan), MAC_DETACH_TIMEOUT) {
        Ok(output) if output.status.success() => {}
        Ok(output) => crate::logging::line(
            "warn",
            &format!("mac update: hdiutil detach exited with {}", output.status),
        ),
        Err(error) => crate::logging::line(
            "warn",
            &format!(
                "mac update: hdiutil detach failed: {}",
                capture_error_summary(&error)
            ),
        ),
    }
    remove_dir_logged(&plan.mount_point, "mount point");
}

fn copy_and_swap_app(plan: &MacInstallPlan) -> Result<(), MacInstallError> {
    if !plan.staged_app.is_dir() {
        return Err(MacInstallError::needs_new_app_cleanup(
            crate::i18n::t("更新包里没有找到 Fullfold 应用，已取消安装；请打开安装包位置手动完成更新")
                .to_string(),
        ));
    }
    match run_mac_tool("ditto", &mac_ditto_args(plan), MAC_DITTO_TIMEOUT) {
        Ok(output) if output.status.success() => {}
        Ok(output) => {
            crate::logging::line(
                "warn",
                &format!("mac update: ditto exited with {}", output.status),
            );
            return Err(MacInstallError::needs_new_app_cleanup(
                crate::i18n::t("复制新版本失败，请打开安装包位置手动完成更新").to_string(),
            ));
        }
        Err(error) => {
            crate::logging::line(
                "warn",
                &format!("mac update: ditto failed: {}", capture_error_summary(&error)),
            );
            let message = match error {
                process::CaptureError::Timeout(_) => crate::i18n::t("复制新版本失败（超时），请打开安装包位置手动完成更新"),
                _ => crate::i18n::t("复制新版本失败，请打开安装包位置手动完成更新"),
            };
            return Err(MacInstallError::needs_new_app_cleanup(message.to_string()));
        }
    }
    match swap_mac_bundles_with(
        plan,
        |from, to| fs::rename(from, to),
        |dir| fs::remove_dir_all(dir),
    ) {
        Ok(()) => Ok(()),
        Err(failure) => {
            let message = failure.user_message(plan);
            crate::logging::line(
                "warn",
                &format!("mac update: bundle swap failed: {message}"),
            );
            // new_app 的清理已由换名阶段按三态结论处理：回滚失败时绝不再删。
            Err(MacInstallError::swap_handled_cleanup(message))
        }
    }
}

/// macOS：挂载 dmg → 复制新 app → 原子换名替换当前 app → detach → 写成功结果。
pub fn run_mac_install(plan: &MacInstallPlan) -> Result<(), String> {
    if let Err(error) = attach_mac_image(plan) {
        detach_and_cleanup_mount(plan);
        return Err(error);
    }
    let install = copy_and_swap_app(plan);
    detach_and_cleanup_mount(plan);
    match install {
        Ok(()) => {
            // 结果写不进去时清掉待办，避免下次启动误报失败。
            if write_result_ok().is_err() {
                clear_pending();
            }
            Ok(())
        }
        Err(error) => {
            if error.remove_new_app {
                remove_dir_logged(&plan.new_app, "new app");
            }
            Err(error.message)
        }
    }
}

/// macOS：在后台等待本进程退出后由 LaunchServices 启动新版，并返回是否成功拉起等待脚本。
pub fn spawn_mac_relaunch(app: &Path, old_pid: u32) -> Result<(), String> {
    let mut cmd = process::new_command("/bin/sh");
    cmd.args(["-c", &mac_relaunch_shell_command(app, old_pid)]);
    process::spawn_detached(&mut cmd).map_err(|error| {
        crate::i18n::tf(
            "无法启动新版应用：{error}，请手动重新打开应用",
            &[("error", format!("{error}"))],
        )
    })
}
