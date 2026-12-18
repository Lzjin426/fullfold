//! macOS update installation planning and execution.

use super::*;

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

/// macOS：挂载 dmg → 复制新 app → 原子换名替换当前 app → detach → 写成功结果。
pub fn run_mac_install(plan: &MacInstallPlan) -> Result<(), String> {
    let attach = process::new_command("hdiutil")
        .args(mac_attach_args(plan))
        .output()
        .map_err(|_| crate::i18n::t("无法打开更新包，请打开安装包位置手动完成更新").to_string())?;
    if !attach.status.success() {
        return Err(crate::i18n::t("无法打开更新包（可能已损坏），请打开安装包位置手动完成更新").to_string());
    }
    let install = (|| -> Result<(), String> {
        if !plan.staged_app.is_dir() {
            return Err(crate::i18n::t("更新包里没有找到 Fullfold 应用，已取消安装；请打开安装包位置手动完成更新")
                .to_string());
        }
        let ditto = process::new_command("ditto")
            .args(mac_ditto_args(plan))
            .output()
            .map_err(|_| crate::i18n::t("复制新版本失败，请打开安装包位置手动完成更新").to_string())?;
        if !ditto.status.success() {
            return Err(crate::i18n::t("复制新版本失败，请打开安装包位置手动完成更新").to_string());
        }
        fs::rename(&plan.app_bundle, &plan.old_app)
            .map_err(|_| crate::i18n::t("替换应用失败，请打开安装包位置手动完成更新").to_string())?;
        if let Err(_) = fs::rename(&plan.new_app, &plan.app_bundle) {
            // 新包没换成，先把旧包放回原位，保证应用仍可启动。
            let _ = fs::rename(&plan.old_app, &plan.app_bundle);
            let _ = fs::remove_dir_all(&plan.new_app);
            return Err(crate::i18n::t("替换应用失败，已保留旧版本；请打开安装包位置手动完成更新").to_string());
        }
        Ok(())
    })();
    let _ = process::new_command("hdiutil")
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
