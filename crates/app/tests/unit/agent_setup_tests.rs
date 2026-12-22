//! 黑盒考卷 3：一键安装软链保护 + 失败续装 + 隔离环境绿灯自检。
//!
//! 临时隔离 HOME：预置 `~/.skillsbase/skills`、Claude/Codex/Cursor 目录与已有其他 skill；
//! 用一个只读受限目录制造失败，断言报告精确失败步且不覆写用户内容；恢复权限后重试成功，
//! 并通过 `fullfold-cli status --json` 绿灯自检。

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::*;

struct Isolated {
    _dir: TempDir,
    home: PathBuf,
    app_data: PathBuf,
    cli_source: PathBuf,
    expected_library: String,
    config_path: Option<PathBuf>,
}

fn write_mock_cli(dir: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let path = dir.join("fullfold-cli.exe");
        if let Ok(real) = std::env::var("FULLFOLD_TEST_REAL_CLI") {
            fs::copy(&real, &path).expect("复制真实 fullfold-cli 供自检验证");
            return path;
        }
        // Windows 上真实 CLI 是原生 exe；用 rustc 生成最小原生桩，避免 .cmd 被当成 exe 启动。
        let src = dir.join("mock_cli.rs");
        fs::write(
            &src,
            "fn main() {\n    println!(\"{{\\\"ok\\\":true,\\\"library\\\":{{\\\"path\\\":\\\"C:/Users/alice/Documents/Fullfold\\\",\\\"name\\\":\\\"Test\\\",\\\"id\\\":\\\"lib_test\\\"}}}}\");\n}\n",
        )
        .unwrap();
        let status = std::process::Command::new("rustc")
            .args(["--edition", "2021", "-O"])
            .arg(&src)
            .arg("-o")
            .arg(&path)
            .output()
            .expect("调用 rustc 生成模拟 CLI");
        assert!(
            status.status.success(),
            "生成模拟 CLI 失败：{}",
            String::from_utf8_lossy(&status.stderr)
        );
        path
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("fullfold-cli");
        fs::write(
            &path,
            "#!/bin/sh\necho '{\"ok\":true,\"library\":{\"path\":\"/Users/alice/Documents/Fullfold\",\"name\":\"Test\",\"id\":\"lib_test\"}}'\n",
        )
        .unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
        path
    }
}

fn restricted(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(dir).unwrap().permissions();
        perms.set_mode(0o555);
        fs::set_permissions(dir, perms).unwrap();
    }
    #[cfg(windows)]
    {
        let user = std::env::var("USERNAME").expect("Windows 需要 USERNAME");
        let status = std::process::Command::new("icacls")
            .arg(dir)
            .arg("/deny")
            .arg(format!("{user}:(OI)(CI)(WD,AD,WEA,WA)"))
            .output()
            .expect("调用 icacls");
        assert!(
            status.status.success(),
            "设置只读目录失败：{}",
            String::from_utf8_lossy(&status.stderr)
        );
    }
}

fn unrestricted(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(dir).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(dir, perms).unwrap();
    }
    #[cfg(windows)]
    {
        let user = std::env::var("USERNAME").expect("Windows 需要 USERNAME");
        let status = std::process::Command::new("icacls")
            .arg(dir)
            .arg("/remove:d")
            .arg(&user)
            .output()
            .expect("调用 icacls");
        assert!(
            status.status.success(),
            "恢复目录权限失败：{}",
            String::from_utf8_lossy(&status.stderr)
        );
    }
}

fn setup() -> Isolated {
    let dir = TempDir::new().expect("临时目录");
    let home = dir.path().join("home");
    let app_data = dir.path().join("appdata");
    let cli_dir = dir.path().join("bundled");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&app_data).unwrap();
    fs::create_dir_all(&cli_dir).unwrap();

    // 用户已有的其他 skill（中心目录与工具目录各一份，绝不能被覆写或删除）。
    let central = home.join(".skillsbase").join("skills");
    fs::create_dir_all(central.join("other-skill")).unwrap();
    fs::write(central.join("other-skill/SKILL.md"), "keep-central").unwrap();
    for tool in [".claude", ".codex", ".cursor"] {
        fs::create_dir_all(home.join(tool).join("skills").join("other-skill")).unwrap();
        fs::write(
            home.join(tool).join("skills/other-skill/SKILL.md"),
            format!("keep-{tool}"),
        )
        .unwrap();
    }
    let cli_source = write_mock_cli(&cli_dir);
    let mut expected_library = mock_library_path().to_string();
    let mut config_path = None;
    // 设置 FULLFOLD_TEST_REAL_CLI 时改用真实 fullfold-cli.exe + 隔离临时库/配置做端到端自检。
    if std::env::var("FULLFOLD_TEST_REAL_CLI").is_ok() {
        let library = dir.path().join("real-library");
        fullfold_core::Fullfold::open(&library).expect("创建隔离临时图库");
        let config = dir.path().join("real-settings.json");
        fs::write(
            &config,
            serde_json::json!({
                "last": library.display().to_string(),
                "cli_enabled": true,
                "cli_write_enabled": false,
            })
            .to_string(),
        )
        .unwrap();
        expected_library = library.display().to_string();
        config_path = Some(config);
    }
    Isolated {
        _dir: dir,
        home,
        app_data,
        cli_source,
        expected_library,
        config_path,
    }
}

fn context(iso: &Isolated) -> AgentSetupContext {
    let mut ctx = AgentSetupContext::isolated(&iso.home, &iso.app_data, Some(iso.cli_source.clone()));
    // 允许外部注入真实 fullfold-cli 做端到端验证（隔离配置仍指向临时目录）。
    if let Some(config) = &iso.config_path {
        ctx.status_env.push((
            "FULLFOLD_CONFIG".to_string(),
            config.display().to_string(),
        ));
    }
    ctx.status_env.push((
        "HOME".to_string(),
        iso.home.display().to_string(),
    ));
    ctx.status_env.push((
        "USERPROFILE".to_string(),
        iso.home.display().to_string(),
    ));
    ctx
}

fn assert_skill_links(iso: &Isolated) {
    let central = iso.home.join(".skillsbase").join("skills").join("fullfold");
    assert!(central.join("SKILL.md").is_file(), "中心技能链接应可读取 SKILL.md");
    let skill_md = fs::read_to_string(central.join("SKILL.md")).unwrap();
    assert!(skill_md.contains("name: fullfold"));
    let guide = fs::read_to_string(central.join("references/guide.md")).unwrap();
    assert!(guide.contains("--folder-id"), "内置技能指南应包含新版 CLI 说明");
    assert!(central.join("scripts/check_update.py").is_file());

    #[cfg(unix)]
    {
        let meta = fs::symlink_metadata(&central).unwrap();
        assert!(meta.file_type().is_symlink(), "中心安装应为软链接");
        let target = fs::read_link(&central).unwrap();
        assert_eq!(
            fs::canonicalize(&target).unwrap(),
            fs::canonicalize(managed_skill_source(&context(iso))).unwrap()
        );
    }

    for tool in [".claude", ".codex", ".cursor"] {
        let link = iso.home.join(tool).join("skills").join("fullfold");
        assert!(
            link.join("SKILL.md").is_file(),
            "{} 应已链接 fullfold 技能",
            tool
        );
        let other = fs::read_to_string(iso.home.join(tool).join("skills/other-skill/SKILL.md")).unwrap();
        assert_eq!(other, format!("keep-{tool}"), "不得覆写用户已有 skill");
    }
    // 用户中心目录里的其他 skill 原样保留。
    let central_other = fs::read_to_string(
        iso.home.join(".skillsbase/skills/other-skill/SKILL.md"),
    )
    .unwrap();
    assert_eq!(central_other, "keep-central");

    let installed = installed_cli_path(&iso.home);
    assert!(installed.is_file(), "fullfold-cli 应安装到用户命令目录：{}", installed.display());
}

#[test]
fn exam3_one_click_install_protects_links_and_resumes_after_permission_failure() {
    let iso = setup();
    let ctx = context(&iso);
    let restricted_dir = iso.home.join(".claude").join("skills");
    restricted(&restricted_dir);

    // 第一次：只读受限目录导致步骤 1（索引 0）失败；不崩溃、精确报告失败步与原因。
    let first = run_steps(&ctx, 0);
    assert!(!first.ready);
    assert_eq!(first.failed_step, Some(0), "应精确报告失败步骤 0（安装技能）");
    let failure = first.failure.expect("应带清晰失败原因");
    assert!(
        failure.contains("fullfold") && failure.contains(".claude"),
        "失败原因应指出受限目标路径：{failure}"
    );
    assert!(matches!(first.outcomes.last(), Some((0, StepState::Failed(_)))));
    assert!(!restricted_dir.join("fullfold").exists(), "失败步骤不得留下假成功");
    // 失败后已有 skill 与用户内容保持原样。
    assert_eq!(
        fs::read_to_string(iso.home.join(".claude/skills/other-skill/SKILL.md")).unwrap(),
        "keep-.claude"
    );
    assert_eq!(
        fs::read_to_string(iso.home.join(".skillsbase/skills/other-skill/SKILL.md")).unwrap(),
        "keep-central"
    );

    // 恢复权限后从失败步骤重试：可续装并全绿。
    unrestricted(&restricted_dir);
    let retry = run_steps(&ctx, first.failed_step.unwrap_or(0));
    assert!(
        retry.ready,
        "恢复权限后重试应成功：failed={:?} reason={:?}",
        retry.failed_step, retry.failure
    );
    assert_eq!(retry.failed_step, None);
    assert_eq!(retry.outcomes.len(), 3, "应从失败步起顺序补齐三步");
    assert!(retry.outcomes.iter().all(|(_, state)| state.is_ok()));
    assert_eq!(retry.library_path.as_deref(), Some(iso.expected_library.as_str()));
    assert_skill_links(&iso);

    // 重新自检：技能已装 + status --json 绿灯 => 已就绪。
    let probe = probe_agent(&ctx);
    assert!(probe.ready, "status={:?}", probe.status);
    assert_eq!(probe.status.as_deref(), Ok(iso.expected_library.as_str()));
    assert!(probe.env.skill_installed);
    assert!(probe.env.cli_path.is_some());
    assert!(probe.env.skillsbase);
    assert_eq!(probe.env.tools.len(), 3, "应探测到 Claude Code / Codex / Cursor");

    // 再次运行一键安装（幂等）：不覆写已有其他 skill，也不破坏已有软链。
    let again = run_steps(&ctx, 0);
    assert!(again.ready, "重复安装应幂等成功：{:?}", again.failure);
    assert_skill_links(&iso);
}

#[test]
fn exam3_respects_existing_skillsbase_symlink_truth_source() {
    let iso = setup();
    // 用用户自己的 checkout 作为 ~/.skillsbase/skills/fullfold 软链真相源。
    let truth = iso._dir.path().join("user-checkout-fullfold");
    fs::create_dir_all(truth.join("references")).unwrap();
    fs::write(truth.join("SKILL.md"), "name: fullfold\ntruth-source\n").unwrap();
    fs::write(truth.join("version.json"), "{}").unwrap();
    let central = iso.home.join(".skillsbase").join("skills").join("fullfold");
    link_dir(&truth, &central);

    let ctx = context(&iso);
    let result = run_steps(&ctx, 0);
    assert!(result.ready, "已有软链真相源时仍应连通：{:?}", result.failure);
    // 中心软链不被替换，内容指向用户 checkout。
    let content = fs::read_to_string(central.join("SKILL.md")).unwrap();
    assert!(content.contains("truth-source"), "不得覆写用户的软链真相源");
    // 各工具目录链接到中心真相源，而不是另建一份新副本。
    for tool in [".claude", ".codex", ".cursor"] {
        let link = iso.home.join(tool).join("skills").join("fullfold");
        let linked = fs::read_to_string(link.join("SKILL.md")).unwrap();
        assert!(linked.contains("truth-source"));
    }
    let probe = probe_agent(&ctx);
    assert!(probe.ready, "status={:?}", probe.status);
}

fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).unwrap();
    }
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_dir(target, link).is_err() {
            let status = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .expect("调用 mklink /J");
            assert!(
                status.status.success(),
                "建立目录链接失败：{}",
                String::from_utf8_lossy(&status.stderr)
            );
        }
    }
}

#[cfg(windows)]
fn mock_library_path() -> &'static str {
    "C:/Users/alice/Documents/Fullfold"
}

#[cfg(unix)]
fn mock_library_path() -> &'static str {
    "/Users/alice/Documents/Fullfold"
}
