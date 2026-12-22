//! 黑盒考卷 3：一键安装软链保护 + 失败续装 + 隔离环境真实 CLI 绿灯自检 + PATH 持久化。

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
    config_path: PathBuf,
}

/// 定位已构建的真实 `fullfold-cli` 可执行文件：默认不依赖环境变量、不使用桩。
fn locate_real_cli() -> PathBuf {
    if let Some(path) = std::env::var_os("FULLFOLD_TEST_REAL_CLI") {
        let path = PathBuf::from(path);
        assert!(
            path.is_file(),
            "FULLFOLD_TEST_REAL_CLI 指向的文件不存在：{}",
            path.display()
        );
        return path;
    }
    let name = if cfg!(windows) {
        "fullfold-cli.exe"
    } else {
        "fullfold-cli"
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().skip(1).take(10) {
            candidates.push(ancestor.join(name));
            candidates.push(ancestor.join("deps").join(name));
        }
    }
    if let Some(target) = std::env::var_os("CARGO_TARGET_DIR") {
        for profile in ["quick", "debug", "release"] {
            candidates.push(PathBuf::from(&target).join(profile).join(name));
        }
    }
    let workspace_target = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target");
    for profile in ["quick", "debug", "release"] {
        candidates.push(workspace_target.join(profile).join(name));
    }
    if let Some(found) = candidates.iter().find(|path| path.is_file()) {
        return found.clone();
    }
    panic!(
        "未找到真实 fullfold-cli 可执行文件（已搜索：{}）。请先构建：cargo build --profile quick --locked -p fullfold-cli（或设置 FULLFOLD_TEST_REAL_CLI 指向真实二进制）",
        candidates
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
}

fn copy_real_cli(dir: &Path) -> PathBuf {
    let source = locate_real_cli();
    let name = source
        .file_name()
        .expect("真实 fullfold-cli 应有文件名")
        .to_os_string();
    let dest = dir.join(name);
    fs::copy(&source, &dest).expect("复制真实 fullfold-cli 供隔离自检");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&dest).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&dest, perms).unwrap();
    }
    dest
}

/// 可控失败桩（仅用于失败步 / 错误原因解析测试；默认真实绿灯用例走真实 CLI）。
fn write_failing_stub_cli(dir: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let path = dir.join("fullfold-cli.exe");
        let src = dir.join("failing_cli.rs");
        fs::write(
            &src,
            r#"fn main() {
    eprintln!("{{\"ok\":false,\"error\":{{\"code\":\"stub_failure\",\"message\":\"stub disabled\"}}}}");
    std::process::exit(1);
}
"#,
        )
        .unwrap();
        let status = std::process::Command::new("rustc")
            .args(["--edition", "2021", "-O"])
            .arg(&src)
            .arg("-o")
            .arg(&path)
            .output()
            .expect("调用 rustc 生成失败桩 CLI");
        assert!(
            status.status.success(),
            "生成失败桩 CLI 失败：{}",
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
            "#!/bin/sh\necho '{\"ok\":false,\"error\":{\"code\":\"stub_failure\",\"message\":\"stub disabled\"}}' >&2\nexit 1\n",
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

    // 默认即使用真实 fullfold-cli 二进制 + 隔离临时图库与配置文件。
    let cli_source = copy_real_cli(&cli_dir);
    let library = dir.path().join("real-library");
    fullfold_core::Fullfold::open(&library).expect("创建隔离临时图库");
    let config_path = dir.path().join("real-settings.json");
    fs::write(
        &config_path,
        serde_json::json!({
            "last": library.display().to_string(),
            "cli_enabled": true,
            "cli_write_enabled": false,
        })
        .to_string(),
    )
    .unwrap();
    let expected_library = library.display().to_string();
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
    let mut ctx =
        AgentSetupContext::isolated(&iso.home, &iso.app_data, Some(iso.cli_source.clone()));
    ctx.status_env.push((
        "FULLFOLD_CONFIG".to_string(),
        iso.config_path.display().to_string(),
    ));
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
fn real_fullfold_cli_status_self_check_is_green_by_default() {
    let iso = setup();
    let size = fs::metadata(&iso.cli_source).expect("读取真实 CLI 元数据").len();
    assert!(
        size > 1_000_000,
        "默认绿灯用例必须复制真实 fullfold-cli 二进制，当前仅 {} 字节",
        size
    );
    let ctx = context(&iso);
    let result = run_steps(&ctx, 0);
    assert!(
        result.ready,
        "真实 fullfold-cli 一键自检应绿灯：failed={:?} reason={:?}",
        result.failed_step, result.failure
    );
    assert_eq!(result.failed_step, None);
    assert_eq!(result.library_path.as_deref(), Some(iso.expected_library.as_str()));
    let probe = probe_agent(&ctx);
    assert!(probe.ready, "status={:?}", probe.status);
    assert_eq!(probe.status.as_deref(), Ok(iso.expected_library.as_str()));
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

#[test]
fn failing_cli_reports_step_2_and_probe_keeps_reason() {
    let iso = setup();
    let stub_dir = iso._dir.path().join("stub");
    fs::create_dir_all(&stub_dir).unwrap();
    let stub = write_failing_stub_cli(&stub_dir);
    let mut ctx = context(&iso);
    ctx.cli_source = Some(stub);

    let result = run_steps(&ctx, 0);
    assert!(!result.ready);
    assert_eq!(result.failed_step, Some(2), "CLI 失败应精确定位步骤 3（索引 2）");
    let reason = result.failure.expect("应带失败原因");
    assert!(reason.contains("stub disabled"), "失败原因应保留 CLI stderr：{reason}");

    let probe = probe_agent(&ctx);
    assert!(!probe.ready);
    assert!(
        probe.status.as_ref().is_err_and(|reason| reason.contains("stub disabled")),
        "probe 应保留 status 失败原因：{:?}",
        probe.status
    );
}

#[test]
fn path_profile_macos_clean_uses_zshrc_and_is_idempotent() {
    let dir = TempDir::new().expect("临时目录");
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let bin = home.join(".local").join("bin");
    let first = ensure_unix_profile_path_for(&home, &bin, true, Some("/bin/zsh")).unwrap();
    assert_eq!(first, home.join(".zshrc"));
    assert!(first.is_file(), "干净 macOS 应写入 ~/.zshrc");
    assert!(!home.join(".profile").exists(), "不得回退只写 zsh 不读取的 ~/.profile");
    let content = fs::read_to_string(&first).unwrap();
    assert!(content.contains("# Fullfold CLI PATH"));
    assert!(content.contains("export PATH=\"$HOME/.local/bin:$PATH\""));
    assert_eq!(content.matches("export PATH=").count(), 1, "首次只应写 1 条 export");

    let snapshot = fs::read(&first).unwrap();
    for _ in 0..2 {
        let again = ensure_unix_profile_path_for(&home, &bin, true, Some("/bin/zsh")).unwrap();
        assert_eq!(again, first);
        assert_eq!(fs::read(&first).unwrap(), snapshot, "重复调用不得重复追加");
    }
}

#[test]
fn path_profile_preserves_non_utf8_user_content_bytes() {
    let dir = TempDir::new().expect("临时目录");
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let zshrc = home.join(".zshrc");
    let original = b"# user config\n\xff\xfe\x00 raw bytes\nexport FOO=\"bar\"\n";
    fs::write(&zshrc, original).unwrap();
    let bin = home.join(".local").join("bin");
    ensure_unix_profile_path_for(&home, &bin, true, Some("/bin/zsh")).unwrap();
    let after = fs::read(&zshrc).unwrap();
    assert!(after.starts_with(original), "用户原内容必须逐字节保留");
    assert_eq!(
        String::from_utf8_lossy(&after).matches("# Fullfold CLI PATH").count(),
        1
    );
    let snapshot = after.clone();
    ensure_unix_profile_path_for(&home, &bin, true, Some("/bin/zsh")).unwrap();
    assert_eq!(fs::read(&zshrc).unwrap(), snapshot, "非 UTF-8 文件重复调用也必须幂等");
}

#[test]
fn path_profile_skips_existing_path_entry_and_rejects_non_file_target() {
    let dir = TempDir::new().expect("临时目录");
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let bin = home.join(".local").join("bin");
    let zshrc = home.join(".zshrc");
    let existing = "# existing\nexport PATH=\"$HOME/.local/bin:/usr/local/bin:$PATH\"\n";
    fs::write(&zshrc, existing).unwrap();
    ensure_unix_profile_path_for(&home, &bin, true, Some("/bin/zsh")).unwrap();
    assert_eq!(
        fs::read_to_string(&zshrc).unwrap(),
        existing,
        "已有 PATH 行包含目标目录时不得重复追加"
    );

    // 展开后的绝对路径形式同样识别。
    let home2 = dir.path().join("home-abs");
    fs::create_dir_all(&home2).unwrap();
    let bin2 = home2.join(".local").join("bin");
    let zshrc2 = home2.join(".zshrc");
    let existing2 = format!("export PATH=\"{}:$PATH\"\n", bin2.display());
    fs::write(&zshrc2, &existing2).unwrap();
    ensure_unix_profile_path_for(&home2, &bin2, true, Some("/bin/zsh")).unwrap();
    assert_eq!(fs::read_to_string(&zshrc2).unwrap(), existing2);

    // 目标路径被目录占用时清晰报错且不覆盖。
    let home3 = dir.path().join("home-dir");
    fs::create_dir_all(home3.join(".zshrc")).unwrap();
    let error = ensure_unix_profile_path_for(&home3, &home3.join(".local/bin"), true, Some("/bin/zsh"))
        .expect_err("目标不是文件应报错");
    assert!(error.contains(".zshrc"), "错误应指出目标路径：{error}");
}

#[test]
fn path_profile_linux_bash_and_sh_selection_idempotent() {
    let dir = TempDir::new().expect("临时目录");
    let home = dir.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let bin = home.join(".local").join("bin");
    assert_eq!(
        select_unix_profile(&home, false, Some("/bin/bash")),
        home.join(".bashrc")
    );
    let bashrc = ensure_unix_profile_path_for(&home, &bin, false, Some("/bin/bash")).unwrap();
    assert_eq!(bashrc, home.join(".bashrc"));
    let snapshot = fs::read(&bashrc).unwrap();
    for _ in 0..2 {
        ensure_unix_profile_path_for(&home, &bin, false, Some("/bin/bash")).unwrap();
        assert_eq!(fs::read(&bashrc).unwrap(), snapshot, "Linux bash 重复写入必须幂等");
    }

    let home_sh = dir.path().join("home-sh");
    fs::create_dir_all(&home_sh).unwrap();
    assert_eq!(
        select_unix_profile(&home_sh, false, Some("/bin/sh")),
        home_sh.join(".profile")
    );
    let profile =
        ensure_unix_profile_path_for(&home_sh, &home_sh.join(".local/bin"), false, Some("/bin/sh"))
            .unwrap();
    assert_eq!(profile, home_sh.join(".profile"));
    assert!(fs::read_to_string(&profile).unwrap().contains("export PATH="));
}

#[test]
fn windows_path_merge_is_idempotent_and_keeps_existing_entries() {
    let bin = Path::new(r"C:\Users\alice\.local\bin");
    let initial = r"%USERPROFILE%\AppData\Local\Microsoft\WindowsApps;C:\Users\alice\Tools";
    let once = merge_windows_path(initial, bin);
    assert_eq!(
        once,
        r"%USERPROFILE%\AppData\Local\Microsoft\WindowsApps;C:\Users\alice\Tools;C:\Users\alice\.local\bin"
    );
    assert_eq!(merge_windows_path(&once, bin), once, "已包含目标目录时必须幂等");
    let quoted = r#"%USERPROFILE%\WindowsApps;"C:\Users\Alice\.local\bin\""#;
    assert_eq!(
        merge_windows_path(quoted, bin),
        quoted,
        "大小写 / 引号 / 尾随分隔符差异不得重复追加"
    );
}

#[test]
fn persist_user_path_branch_is_isolated_and_idempotent() {
    let iso = setup();
    #[cfg(windows)]
    let store = {
        let store = iso._dir.path().join("isolated-user-path.txt");
        fs::write(
            &store,
            r"C:\Users\alice\WindowsApps;C:\Users\alice\Tools",
        )
        .unwrap();
        store
    };
    let ctx = context(&iso).with_persist_user_path(true);
    #[cfg(windows)]
    let ctx = ctx.with_user_path_store(&store);

    for _ in 0..3 {
        let result = run_steps(&ctx, 0);
        assert!(
            result.ready,
            "开启 persist PATH 后重复安装应成功：failed={:?} reason={:?}",
            result.failed_step, result.failure
        );
    }

    #[cfg(windows)]
    {
        let stored = fs::read_to_string(&store).unwrap();
        let bin = user_bin_dir(&iso.home).display().to_string();
        let entries: Vec<&str> = stored.split(';').collect();
        assert_eq!(
            entries
                .iter()
                .filter(|entry| entry.eq_ignore_ascii_case(&bin))
                .count(),
            1,
            "Windows 隔离 PATH 只应追加一次：{stored}"
        );
        assert!(
            stored.contains(r"C:\Users\alice\Tools"),
            "已有 PATH 条目必须保留：{stored}"
        );
    }

    #[cfg(unix)]
    {
        let shell = std::env::var("SHELL").ok();
        let profile = select_unix_profile(&iso.home, cfg!(target_os = "macos"), shell.as_deref());
        assert!(
            profile.is_file(),
            "应在隔离 HOME 写入当前 shell 启动文件：{}",
            profile.display()
        );
        let content = fs::read_to_string(&profile).unwrap();
        assert_eq!(
            content.matches("# Fullfold CLI PATH").count(),
            1,
            "PATH 片段应只有 1 份：{content}"
        );
        assert_eq!(content.matches("export PATH=").count(), 1, "只保留 1 条 export：{content}");
    }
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
