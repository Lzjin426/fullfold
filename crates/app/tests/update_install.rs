//! Update installation command and state contract tests.

use fullfold_app::update_install::*;
use std::cell::RefCell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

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
            // 失败文案面向用户：说明可能被拦截/占用，并给出打开安装包的兜底。
            assert!(message.contains("拦截"), "{message}");
            assert!(message.contains("安装包"), "{message}");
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
        "无法启动安装程序（可能被系统拦截），可打开安装包位置手动完成更新"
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
            version: "9.9.5".to_string(),
            installer: PathBuf::from("C:/Users/alice/AppData/Local/Temp/fullfold-updates/Fullfold-v9.9.5-windows-x64.zip"),
        }),
    };
    assert_eq!(InstallOutcomeState::from_json(&ready.to_json()), ready);
    assert_eq!(ready.ready.as_ref().map(|r| r.version.as_str()), Some("9.9.5"));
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
    let relaunch = mac_relaunch_shell_command(&plan.app_bundle, 4242);
    assert_eq!(
        relaunch,
        "while kill -0 4242 2>/dev/null; do sleep 0.1; done; open -n '/Applications/Fullfold.app'"
    );
    assert!(
        !relaunch.contains("sleep 2"),
        "重启脚本必须等旧进程退出，不能靠固定延时导致双实例"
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
    let command = mac_relaunch_shell_command(app, 99);
    assert_eq!(
        command,
        "while kill -0 99 2>/dev/null; do sleep 0.1; done; open -n '/Users/alice/O'\\''Brien Apps/Fullfold.app'"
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

fn mac_swap_plan(root: &Path) -> (MacInstallPlan, PathBuf, PathBuf, PathBuf) {
    let app_bundle = root.join("Fullfold.app");
    let new_app = root.join("Fullfold.app.new-1");
    let old_app = root.join("Fullfold.app.old-1");
    fs::create_dir_all(app_bundle.join("Contents")).unwrap();
    fs::write(app_bundle.join("marker"), b"old").unwrap();
    fs::create_dir_all(new_app.join("Contents")).unwrap();
    fs::write(new_app.join("marker"), b"new").unwrap();
    let plan = MacInstallPlan {
        dmg: root.join("Fullfold-v9.9.9.dmg"),
        mount_point: root.join("fullfold-dmg-1"),
        app_bundle: app_bundle.clone(),
        staged_app: root.join("staged").join("Fullfold.app"),
        new_app: new_app.clone(),
        old_app: old_app.clone(),
    };
    (plan, app_bundle, new_app, old_app)
}

#[test]
fn mac_swap_success_replaces_bundle_and_removes_old_app() {
    let dir = tempfile::tempdir().unwrap();
    let (plan, app, new_app, old_app) = mac_swap_plan(dir.path());
    let removed = RefCell::new(Vec::new());
    let result = swap_mac_bundles_with(
        &plan,
        |from, to| fs::rename(from, to),
        |path| {
            removed.borrow_mut().push(path.to_path_buf());
            fs::remove_dir_all(path)
        },
    );
    assert!(result.is_ok(), "正常换名应成功：{result:?}");
    assert_eq!(fs::read(app.join("marker")).unwrap(), b"new");
    assert!(!new_app.exists());
    assert!(!old_app.exists());
    assert_eq!(removed.borrow().as_slice(), &[old_app]);
}

#[test]
fn mac_swap_first_rename_failure_reports_os_error_and_cleans_new_app() {
    let dir = tempfile::tempdir().unwrap();
    let (plan, app, new_app, old_app) = mac_swap_plan(dir.path());
    let failure = swap_mac_bundles_with(
        &plan,
        |_, _| Err(io::Error::new(io::ErrorKind::PermissionDenied, "first rename denied")),
        |path| fs::remove_dir_all(path),
    )
    .expect_err("第一次换名必须失败");
    assert!(matches!(failure, MacSwapFailure::FirstRename { .. }));
    assert!(failure.may_remove_new_app());
    assert_eq!(fs::read(app.join("marker")).unwrap(), b"old");
    assert!(!old_app.exists());
    assert!(!new_app.exists(), "旧包未动时 new_app 可安全清理");
    let message = failure.user_message(&plan);
    assert!(message.contains("替换应用失败"), "{message}");
    assert!(message.contains("first rename denied"), "必须保留首次真实 OS 错误：{message}");
    assert!(!message.contains("已恢复旧版本"));
    assert!(!message.contains("已保留旧版本"));
}

#[test]
fn mac_swap_rollback_success_restores_old_app_before_removing_new_app() {
    let dir = tempfile::tempdir().unwrap();
    let (plan, app, new_app, old_app) = mac_swap_plan(dir.path());
    let failure = swap_mac_bundles_with(
        &plan,
        |from, to| {
            if from == new_app && to == app {
                Err(io::Error::new(io::ErrorKind::AlreadyExists, "target busy"))
            } else {
                fs::rename(from, to)
            }
        },
        |path| fs::remove_dir_all(path),
    )
    .expect_err("第二次换名必须失败");
    assert!(matches!(failure, MacSwapFailure::RolledBack { .. }));
    assert!(failure.may_remove_new_app());
    assert_eq!(fs::read(app.join("marker")).unwrap(), b"old", "旧包必须回位");
    assert!(!new_app.exists(), "确认旧包回位后才删除 new_app");
    assert!(!old_app.exists());
    let message = failure.user_message(&plan);
    assert!(message.contains("替换应用失败"), "{message}");
    assert!(message.contains("已恢复旧版本"), "{message}");
    assert!(message.contains("target busy"), "必须保留换包失败的真实 OS 错误：{message}");
    assert!(!message.contains("已保留旧版本"));
}

#[test]
fn mac_swap_rollback_failure_preserves_both_bundles_and_reports_paths() {
    let dir = tempfile::tempdir().unwrap();
    let (plan, app, new_app, old_app) = mac_swap_plan(dir.path());
    let removed = RefCell::new(Vec::new());
    let failure = swap_mac_bundles_with(
        &plan,
        |from, to| {
            if from == new_app && to == app {
                Err(io::Error::new(io::ErrorKind::AlreadyExists, "swap busy"))
            } else if from == old_app && to == app {
                Err(io::Error::new(io::ErrorKind::PermissionDenied, "rollback denied"))
            } else {
                fs::rename(from, to)
            }
        },
        |path| {
            removed.borrow_mut().push(path.to_path_buf());
            fs::remove_dir_all(path)
        },
    )
    .expect_err("换名与回滚都必须失败");
    assert!(matches!(failure, MacSwapFailure::RollbackFailed { .. }));
    assert!(!failure.may_remove_new_app());
    assert!(!app.exists(), "二次换名与回滚都失败后不能伪造应用仍在原位");
    assert_eq!(fs::read(old_app.join("marker")).unwrap(), b"old");
    assert_eq!(fs::read(new_app.join("marker")).unwrap(), b"new");
    assert!(removed.borrow().is_empty(), "回滚失败绝不能删除 new_app / old_app");
    let message = failure.user_message(&plan);
    assert!(message.contains("swap busy"), "{message}");
    assert!(message.contains("rollback denied"), "{message}");
    assert!(message.contains(&old_app.display().to_string()), "必须给出旧包真实路径：{message}");
    assert!(message.contains(&new_app.display().to_string()), "必须给出新包真实路径：{message}");
    assert!(!message.contains("已保留旧版本"));
}

#[test]
fn mac_swap_old_removal_failure_does_not_change_success() {
    let dir = tempfile::tempdir().unwrap();
    let (plan, app, new_app, old_app) = mac_swap_plan(dir.path());
    let result = swap_mac_bundles_with(
        &plan,
        |from, to| fs::rename(from, to),
        |_| Err(io::Error::new(io::ErrorKind::PermissionDenied, "old removal denied")),
    );
    assert!(result.is_ok(), "旧包删除失败不得推翻已成功的新包替换：{result:?}");
    assert_eq!(fs::read(app.join("marker")).unwrap(), b"new");
    assert!(!new_app.exists());
    assert!(old_app.exists(), "删除失败时旧包仅保留在旁，不影响新版结论");
}
