//! 设置 › Agent 技能：零终端一键接入（跨平台路径、软链 / 目录联接与连通自检）。
//!
//! 所有平台差异（macOS / Linux 软链、Windows 目录联接与 exe 复制、用户 PATH 写入）
//! 都收口在本模块；界面层只调用这里的纯结果与状态，不直接操作进程或写盘。

#[cfg(not(target_family = "wasm"))]
mod imp {
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use crate::platform::caps;
    use crate::platform::process::{self, CaptureError};

    /// 内置 `skills/fullfold` 的 embed 文件集合（与仓库同一份源文件）。
    const BUNDLED_SKILL_FILES: &[(&str, &str)] = &[
        ("SKILL.md", include_str!("../../../../skills/fullfold/SKILL.md")),
        (
            "references/guide.md",
            include_str!("../../../../skills/fullfold/references/guide.md"),
        ),
        (
            "version.json",
            include_str!("../../../../skills/fullfold/version.json"),
        ),
        (
            "scripts/check_update.py",
            include_str!("../../../../skills/fullfold/scripts/check_update.py"),
        ),
        (
            "scripts/test_check_update.py",
            include_str!("../../../../skills/fullfold/scripts/test_check_update.py"),
        ),
    ];

    /// 一键接入步骤数：安装技能 → 配置命令路径 → 连通自检。
    pub(crate) const STEP_COUNT: usize = 3;
    /// 步骤稳定键：界面层按索引映射 i18n 文案。
    pub(crate) const STEP_KEYS: [&str; STEP_COUNT] = ["skill", "cli", "status"];

    /// 可探测的常见 AI 工具。
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub(crate) enum AgentTool {
        /// Claude Code。
        ClaudeCode,
        /// Codex。
        Codex,
        /// Cursor。
        Cursor,
        /// OpenCode。
        OpenCode,
        /// Gemini / Antigravity。
        Gemini,
    }

    impl AgentTool {
        /// 固定展示顺序。
        pub(crate) const ALL: [Self; 5] = [
            Self::ClaudeCode,
            Self::Codex,
            Self::Cursor,
            Self::OpenCode,
            Self::Gemini,
        ];

        /// 界面徽标文案。
        pub(crate) const fn label(self) -> &'static str {
            match self {
                Self::ClaudeCode => "Claude Code",
                Self::Codex => "Codex",
                Self::Cursor => "Cursor",
                Self::OpenCode => "OpenCode",
                Self::Gemini => "Gemini / Antigravity",
            }
        }

        fn home_bases(self, home: &Path) -> Vec<PathBuf> {
            match self {
                Self::ClaudeCode => vec![home.join(".claude")],
                Self::Codex => vec![home.join(".codex")],
                Self::Cursor => vec![home.join(".cursor")],
                Self::OpenCode => vec![
                    home.join(".config").join("opencode"),
                    home.join(".opencode"),
                ],
                Self::Gemini => vec![home.join(".gemini"), home.join(".antigravity")],
            }
        }

        fn binary_names(self) -> &'static [&'static str] {
            match self {
                Self::ClaudeCode => &["claude"],
                Self::Codex => &["codex"],
                Self::Cursor => &["cursor", "cursor-agent"],
                Self::OpenCode => &["opencode"],
                Self::Gemini => &["gemini", "antigravity"],
            }
        }
    }

    /// 环境探测结果。
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub(crate) struct AgentEnvInfo {
        /// 本机已安装的 AI 工具。
        pub(crate) tools: Vec<AgentTool>,
        /// 是否已存在 `~/.skillsbase/skills`。
        pub(crate) skillsbase: bool,
        /// 可用的 fullfold-cli 路径（已安装路径优先，其次随应用分发 PATH / 同级目录）。
        pub(crate) cli_path: Option<PathBuf>,
        /// 用户命令目录里的 CLI 安装路径（`~/.local/bin/fullfold-cli[.exe]`）。
        pub(crate) installed_cli: Option<PathBuf>,
        /// fullfold 技能是否已安装（中心目录 + 已检测工具目录）。
        pub(crate) skill_installed: bool,
    }

    /// 单步结果。
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) enum StepState {
        /// 尚未开始。
        Pending,
        /// 成功。
        Ok,
        /// 失败（含清晰原因）。
        Failed(String),
    }

    impl StepState {
        /// 是否成功。
        pub(crate) fn is_ok(&self) -> bool {
            matches!(self, Self::Ok)
        }
    }

    /// 一键接入上下文。生产用 [`AgentSetupContext::from_current`]，测试可显式注入隔离路径。
    #[derive(Clone, Debug)]
    pub(crate) struct AgentSetupContext {
        /// 用户主目录（探测工具目录、写入技能链接与命令目录）。
        pub(crate) home: PathBuf,
        /// 应用可写数据目录（存放内置技能的可更新源文件）。
        pub(crate) app_data: PathBuf,
        /// 随应用分发的 fullfold-cli 源路径；`None` 时自动探测。
        pub(crate) cli_source: Option<PathBuf>,
        /// 是否写入用户级 PATH（测试隔离时关闭）。
        pub(crate) persist_user_path: bool,
        /// 是否按 PATH 探测全局安装的 AI 工具可执行文件（隔离测试关闭，避免宿主机泄漏）。
        pub(crate) scan_path_tools: bool,
        /// 附加到自检子进程的环境变量（测试隔离 HOME/配置用）。
        pub(crate) status_env: Vec<(String, String)>,
    }

    impl AgentSetupContext {
        /// 从当前运行环境构造（使用真实 HOME 与当前版本配置目录）。
        pub(crate) fn from_current() -> Option<Self> {
            let home = caps::home_dir()?;
            let app_data = crate::settings::config_dir()?;
            Some(Self {
                home,
                app_data,
                cli_source: caps::find_fullfold_cli(),
                persist_user_path: true,
                scan_path_tools: true,
                status_env: Vec::new(),
            })
        }

        /// 测试 / 隔离安装上下文。
        pub(crate) fn isolated(
            home: impl Into<PathBuf>,
            app_data: impl Into<PathBuf>,
            cli_source: Option<PathBuf>,
        ) -> Self {
            Self {
                home: home.into(),
                app_data: app_data.into(),
                cli_source,
                persist_user_path: false,
                scan_path_tools: false,
                status_env: Vec::new(),
            }
        }

        /// 追加自检子进程环境变量（同名覆盖）。
        pub(crate) fn with_status_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
            self.status_env.push((key.into(), value.into()));
            self
        }
    }

    /// 一键接入执行结果（供界面增量合并步骤状态）。
    #[derive(Clone, Debug)]
    pub(crate) struct AgentRunResult {
        /// 本次实际尝试的步骤及结果（成功步骤 + 首个失败步骤）。
        pub(crate) outcomes: Vec<(usize, StepState)>,
        /// 首个失败步骤索引。
        pub(crate) failed_step: Option<usize>,
        /// 失败原因。
        pub(crate) failure: Option<String>,
        /// 从本次起始步起是否全部成功。
        pub(crate) ready: bool,
        /// 最新环境探测结果。
        pub(crate) env: AgentEnvInfo,
        /// 自检返回的图库路径。
        pub(crate) library_path: Option<String>,
    }

    /// 重新自检结果。
    #[derive(Clone, Debug)]
    pub(crate) struct AgentProbeReport {
        /// 环境探测结果。
        pub(crate) env: AgentEnvInfo,
        /// 自检结果：成功为图库路径，失败为原因。
        pub(crate) status: Result<String, String>,
        /// 是否完全就绪（技能已安装且 `status --json` 为绿灯）。
        pub(crate) ready: bool,
    }

    /// 内置技能的可更新源目录（应用数据目录下）。
    pub(crate) fn managed_skill_source(ctx: &AgentSetupContext) -> PathBuf {
        ctx.app_data.join("agent-skill").join("fullfold")
    }

    /// 中心技能目录 `~/.skillsbase/skills`。
    pub(crate) fn central_skills_dir(home: &Path) -> PathBuf {
        home.join(".skillsbase").join("skills")
    }

    /// 中心 fullfold 技能入口 `~/.skillsbase/skills/fullfold`。
    pub(crate) fn central_skill_link(home: &Path) -> PathBuf {
        central_skills_dir(home).join("fullfold")
    }

    /// 用户命令目录 `~/.local/bin`。
    pub(crate) fn user_bin_dir(home: &Path) -> PathBuf {
        home.join(".local").join("bin")
    }

    /// 安装后的 CLI 路径。
    pub(crate) fn installed_cli_path(home: &Path) -> PathBuf {
        user_bin_dir(home).join(caps::caps().fullfold_cli_exe)
    }

    fn env_has_bin(name: &str) -> bool {
        let exe = if caps::caps().is_windows {
            format!("{name}.exe")
        } else {
            name.to_string()
        };
        let Ok(path_var) = std::env::var("PATH") else {
            return false;
        };
        path_var
            .split(caps::caps().path_env_sep)
            .filter(|dir| !dir.is_empty())
            .any(|dir| Path::new(dir).join(&exe).is_file() || Path::new(dir).join(name).is_file())
    }

    fn detect_tools(ctx: &AgentSetupContext) -> Vec<AgentTool> {
        AgentTool::ALL
            .into_iter()
            .filter(|tool| {
                tool.home_bases(&ctx.home).iter().any(|base| base.is_dir())
                    || (ctx.scan_path_tools
                        && tool.binary_names().iter().any(|name| env_has_bin(name)))
            })
            .collect()
    }

    fn link_present(path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok()
    }

    fn target_links(home: &Path, tools: &[AgentTool]) -> Vec<PathBuf> {
        let mut links = vec![central_skill_link(home)];
        for tool in tools {
            for base in tool.home_bases(home) {
                if base.is_dir() {
                    links.push(base.join("skills").join("fullfold"));
                }
            }
        }
        links
    }

    fn skill_installed(home: &Path, tools: &[AgentTool]) -> bool {
        let central = central_skill_link(home);
        if !link_present(&central) || !central.join("SKILL.md").is_file() {
            return false;
        }
        target_links(home, tools).iter().all(|path| link_present(path))
    }

    fn resolve_cli(ctx: &AgentSetupContext) -> Option<PathBuf> {
        let installed = installed_cli_path(&ctx.home);
        if installed.is_file() {
            return Some(installed);
        }
        if let Some(source) = ctx.cli_source.as_ref().filter(|path| path.is_file()) {
            return Some(source.clone());
        }
        caps::find_fullfold_cli()
    }

    /// 只读探测本机 AI 工具、skillsbase、CLI 与技能安装状态（不写盘、不起进程）。
    pub(crate) fn probe_local(ctx: &AgentSetupContext) -> AgentEnvInfo {
        let tools = detect_tools(ctx);
        let installed = installed_cli_path(&ctx.home);
        AgentEnvInfo {
            skillsbase: central_skills_dir(&ctx.home).is_dir(),
            skill_installed: skill_installed(&ctx.home, &tools),
            cli_path: resolve_cli(ctx),
            installed_cli: installed.is_file().then_some(installed),
            tools,
        }
    }

    fn write_bundled_skill(source: &Path) -> Result<(), String> {
        for (rel, content) in BUNDLED_SKILL_FILES {
            let path = source.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|error| {
                    format!("无法创建技能源目录 {}：{error}", parent.display())
                })?;
            }
            let unchanged = fs::read(&path)
                .map(|existing| existing == content.as_bytes())
                .unwrap_or(false);
            if !unchanged {
                fs::write(&path, content)
                    .map_err(|error| format!("无法写入内置技能文件 {}：{error}", path.display()))?;
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    fn create_dir_link(link: &Path, target: &Path) -> io::Result<()> {
        std::os::unix::fs::symlink(target, link)
    }

    #[cfg(windows)]
    fn create_dir_link(link: &Path, target: &Path) -> io::Result<()> {
        match std::os::windows::fs::symlink_dir(target, link) {
            Ok(()) => Ok(()),
            Err(symlink_error) => {
                // 普通用户没有创建符号链接权限时退回 NTFS 目录联接（无需管理员）。
                let out = process::new_command("cmd")
                    .arg("/C")
                    .arg("mklink")
                    .arg("/J")
                    .arg(link)
                    .arg(target)
                    .output();
                match out {
                    Ok(output) if output.status.success() => Ok(()),
                    Ok(output) => {
                        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
                        let message = if detail.is_empty() {
                            format!("{symlink_error}")
                        } else {
                            format!("{symlink_error}；mklink /J：{detail}")
                        };
                        Err(io::Error::new(io::ErrorKind::Other, message))
                    }
                    Err(error) => Err(error),
                }
            }
        }
    }

    /// 步骤 1：物化内置技能源，优先用软链安装到中心目录与各 AI 工具目录，不覆写已有用户内容。
    fn install_skill(ctx: &AgentSetupContext) -> Result<String, String> {
        let source = managed_skill_source(ctx);
        write_bundled_skill(&source)?;
        let source_abs = std::path::absolute(&source).unwrap_or_else(|_| source.clone());
        let central_link = central_skill_link(&ctx.home);
        if let Some(parent) = central_link.parent() {
            if parent.exists() && !parent.is_dir() {
                return Err(format!("无法创建技能目录 {}：同名文件已存在", parent.display()));
            }
            fs::create_dir_all(parent)
                .map_err(|error| format!("无法创建技能目录 {}：{error}", parent.display()))?;
        }
        let canonical: PathBuf;
        if link_present(&central_link) {
            if central_link.join("SKILL.md").is_file() {
                // 已有用户自己的 fullfold 技能或软链真相源：尊重它，不覆写。
                canonical = central_link.clone();
            } else {
                return Err(format!(
                    "目标已存在但不是 Fullfold 技能，未覆盖：{}",
                    central_link.display()
                ));
            }
        } else {
            create_dir_link(&central_link, &source_abs).map_err(|error| {
                format!(
                    "无法创建技能软链接 {} → {}：{error}",
                    central_link.display(),
                    source_abs.display()
                )
            })?;
            canonical = central_link.clone();
        }

        let tools = detect_tools(ctx);
        for tool in tools {
            let existing_bases: Vec<PathBuf> = tool
                .home_bases(&ctx.home)
                .into_iter()
                .filter(|base| base.is_dir())
                .collect();
            let bases = if existing_bases.is_empty() {
                vec![tool.home_bases(&ctx.home).into_iter().next().unwrap()]
            } else {
                existing_bases
            };
            for base in bases {
                let link = base.join("skills").join("fullfold");
                if link_present(&link) {
                    if link.join("SKILL.md").is_file() {
                        continue;
                    }
                    return Err(format!(
                        "目标已存在但不是 Fullfold 技能，未覆盖：{}",
                        link.display()
                    ));
                }
                if let Some(parent) = link.parent() {
                    fs::create_dir_all(parent).map_err(|error| {
                        format!("无法创建技能目录 {}：{error}", parent.display())
                    })?;
                }
                create_dir_link(&link, &canonical).map_err(|error| {
                    format!(
                        "无法为 {} 创建 Fullfold 技能链接 {}：{error}",
                        tool.label(),
                        link.display()
                    )
                })?;
            }
        }
        Ok(format!("已安装 Fullfold 技能：{}", canonical.display()))
    }

    #[cfg(unix)]
    fn create_file_link(source: &Path, link: &Path) -> io::Result<()> {
        std::os::unix::fs::symlink(source, link)
    }

    #[cfg(windows)]
    fn create_file_link(source: &Path, link: &Path) -> io::Result<()> {
        fs::copy(source, link).map(|_| ())
    }

    fn ensure_unix_profile_path(home: &Path, bin_dir: &Path) -> Result<(), String> {
        let needle = bin_dir.display().to_string();
        let profile = [
            home.join(".zshrc"),
            home.join(".bashrc"),
            home.join(".profile"),
        ]
        .into_iter()
        .find(|path| path.is_file())
        .unwrap_or_else(|| home.join(".profile"));
        let existing = fs::read_to_string(&profile).unwrap_or_default();
        if existing.contains(&needle) {
            return Ok(());
        }
        let export_dir = if bin_dir == home.join(".local").join("bin") {
            "$HOME/.local/bin".to_string()
        } else {
            shell_quote(&needle)
        };
        let mut next = existing;
        if !next.is_empty() && !next.ends_with('\n') {
            next.push('\n');
        }
        next.push_str(&format!("export PATH=\"{export_dir}:$PATH\"\n"));
        fs::write(&profile, next)
            .map_err(|error| format!("无法更新 {}：{error}", profile.display()))
    }

    #[cfg(unix)]
    fn ensure_user_path(home: &Path, bin_dir: &Path) -> Result<(), String> {
        ensure_unix_profile_path(home, bin_dir)
    }

    #[cfg(windows)]
    fn path_contains(path_value: &str, bin_dir: &Path) -> bool {
        let wanted = bin_dir
            .display()
            .to_string()
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase();
        path_value
            .split(';')
            .map(|entry| entry.trim().trim_matches('"').trim_end_matches(['\\', '/']).to_ascii_lowercase())
            .any(|entry| entry == wanted)
    }

    #[cfg(windows)]
    fn ensure_user_path(_home: &Path, bin_dir: &Path) -> Result<(), String> {
        let temp = std::env::temp_dir().join(format!(
            "fullfold-user-path-{}-{}.txt",
            std::process::id(),
            web_time::Instant::now().elapsed().as_nanos()
        ));
        let ps_path = temp.display().to_string().replace('\'', "''");
        let script = format!(
            "$p = [Environment]::GetEnvironmentVariable('Path','User'); [IO.File]::WriteAllText('{ps_path}', [string]$p, [Text.UTF8Encoding]::new($false))"
        );
        let status = process::new_command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .status()
            .map_err(|error| format!("无法读取用户 PATH：{error}"))?;
        let current = fs::read_to_string(&temp).unwrap_or_default();
        let _ = fs::remove_file(&temp);
        if !status.success() {
            return Err("无法读取用户 PATH（powershell 返回失败）".to_string());
        }
        if path_contains(&current, bin_dir) {
            return Ok(());
        }
        let mut next = current.trim_end().trim_matches(';').to_string();
        if !next.is_empty() {
            next.push(';');
        }
        next.push_str(&bin_dir.display().to_string());
        let status = process::new_command("reg")
            .args([
                "add",
                "HKCU\\Environment",
                "/v",
                "Path",
                "/t",
                "REG_EXPAND_SZ",
                "/d",
                &next,
                "/f",
            ])
            .status()
            .map_err(|error| format!("无法写入用户 PATH：{error}"))?;
        if !status.success() {
            return Err("无法写入用户 PATH（reg add 返回失败）".to_string());
        }
        Ok(())
    }

    /// 步骤 2：把 fullfold-cli 软链 / 复制到用户命令目录，并按需写入用户 PATH。
    fn configure_cli(ctx: &AgentSetupContext) -> Result<String, String> {
        let source = resolve_cli(ctx).ok_or_else(|| {
            "未找到 fullfold-cli：请确认 Fullfold 桌面端安装完整，或手动指定 fullfold-cli 路径"
                .to_string()
        })?;
        let bin_dir = user_bin_dir(&ctx.home);
        fs::create_dir_all(&bin_dir)
            .map_err(|error| format!("无法创建命令目录 {}：{error}", bin_dir.display()))?;
        let dest = bin_dir.join(caps::caps().fullfold_cli_exe);
        let same_file = fs::canonicalize(&source)
            .ok()
            .zip(fs::canonicalize(&dest).ok())
            .is_some_and(|(a, b)| a == b);
        if !same_file && source != dest {
            let tmp = bin_dir.join(format!(
                ".{}.{}.tmp",
                caps::caps().fullfold_cli_exe,
                std::process::id()
            ));
            let _ = fs::remove_file(&tmp);
            create_file_link(&source, &tmp)
                .map_err(|error| format!("无法写入命令路径 {}：{error}", dest.display()))?;
            #[cfg(windows)]
            let _ = fs::remove_file(&dest);
            if let Err(error) = fs::rename(&tmp, &dest) {
                let _ = fs::remove_file(&tmp);
                return Err(format!("无法写入命令路径 {}：{error}", dest.display()));
            }
        }
        if ctx.persist_user_path {
            ensure_user_path(&ctx.home, &bin_dir)?;
        }
        Ok(format!("已配置 fullfold-cli：{}", dest.display()))
    }

    #[cfg(windows)]
    fn status_command(cli: &Path) -> std::process::Command {
        let ext = cli
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "cmd" | "bat") {
            use std::os::windows::process::CommandExt;
            let mut cmd = process::new_command("cmd");
            cmd.raw_arg(format!("/C \"\"{}\" status --json\"", cli.display()));
            cmd
        } else {
            let mut cmd = process::new_command(cli);
            cmd.args(["status", "--json"]);
            cmd
        }
    }

    #[cfg(not(windows))]
    fn status_command(cli: &Path) -> std::process::Command {
        let mut cmd = process::new_command(cli);
        cmd.args(["status", "--json"]);
        cmd
    }

    /// 步骤 3：真实拉起 `fullfold-cli status --json` 并校验 `ok` 与图库路径。
    fn run_status(ctx: &AgentSetupContext, cli: &Path) -> Result<String, String> {
        let mut cmd = status_command(cli);
        for (key, value) in &ctx.status_env {
            cmd.env(key, value);
        }
        let captured = process::run_command_capture(cmd, None, Duration::from_secs(10))
            .map_err(|error| match error {
                CaptureError::Spawn(e) => format!("无法启动 fullfold-cli：{e}"),
                CaptureError::Timeout(_) => "fullfold-cli status 超时（10 秒）".to_string(),
                CaptureError::Wait(e) => format!("等待 fullfold-cli 失败：{e}"),
            })?;
        let stdout = String::from_utf8_lossy(&captured.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&captured.stderr).trim().to_string();
        if !captured.status.success() {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&stderr) {
                let code = value["error"]["code"].as_str().unwrap_or("");
                let message = value["error"]["message"].as_str().unwrap_or("");
                if code == "cli_disabled" {
                    return Err("命令行工具尚未开启（请点击「一键安装并配置」）".to_string());
                }
                if !message.is_empty() {
                    return Err(format!("自检失败：{message}"));
                }
            }
            let detail = if stderr.is_empty() { stdout } else { stderr };
            return Err(format!("自检失败（退出码 {:?}）：{detail}", captured.status.code()));
        }
        let value: serde_json::Value = serde_json::from_str(&stdout)
            .map_err(|error| format!("fullfold-cli status --json 返回无法解析的结果：{error}"))?;
        if value["ok"] != serde_json::Value::Bool(true) {
            return Err(format!("fullfold-cli status 未返回 ok：{stdout}"));
        }
        let library = value["library"]["path"].as_str().unwrap_or("").trim();
        if library.is_empty() {
            return Err("fullfold-cli 已连通，但尚未打开任何图库（请先在 Fullfold 中打开图库）".to_string());
        }
        Ok(library.to_string())
    }

    /// 从 `start_step` 开始顺序执行一键接入步骤；失败即停并报告精确步骤与原因，可续装。
    pub(crate) fn run_steps(ctx: &AgentSetupContext, start_step: usize) -> AgentRunResult {
        let mut outcomes = Vec::new();
        let mut failed_step = None;
        let mut failure = None;
        let mut library_path = None;
        let steps = start_step..STEP_COUNT;
        for step in steps {
            let result: Result<String, String> = match step {
                0 => install_skill(ctx),
                1 => configure_cli(ctx),
                2 => {
                    let env = probe_local(ctx);
                    let cli = installed_cli_path(&ctx.home)
                        .is_file()
                        .then(|| installed_cli_path(&ctx.home))
                        .or(env.cli_path);
                    match cli {
                        Some(cli) => run_status(ctx, &cli).map(|library| {
                            library_path = Some(library.clone());
                            format!("已连通：{library}")
                        }),
                        None => Err("未找到 fullfold-cli，无法连通自检".to_string()),
                    }
                }
                _ => Ok(String::new()),
            };
            match result {
                Ok(_) => outcomes.push((step, StepState::Ok)),
                Err(message) => {
                    outcomes.push((step, StepState::Failed(message.clone())));
                    failed_step = Some(step);
                    failure = Some(message);
                    break;
                }
            }
        }
        let ready = failed_step.is_none() && start_step <= STEP_COUNT;
        AgentRunResult {
            outcomes,
            failed_step,
            failure,
            ready,
            env: probe_local(ctx),
            library_path,
        }
    }

    /// 重新自检：探测环境，并在技能已安装时实际拉起 `status --json`。
    pub(crate) fn probe_agent(ctx: &AgentSetupContext) -> AgentProbeReport {
        let env = probe_local(ctx);
        let status = if env.skill_installed {
            match env
                .installed_cli
                .clone()
                .or_else(|| env.cli_path.clone())
            {
                Some(cli) => run_status(ctx, &cli),
                None => Err("未找到 fullfold-cli（请点击「一键安装并配置」）".to_string()),
            }
        } else {
            Err("尚未安装 Fullfold 技能".to_string())
        };
        let ready = env.skill_installed && status.is_ok();
        AgentProbeReport { env, status, ready }
    }

    /// 供 PATH 配置引用的双引号转义。
    pub(crate) fn shell_quote(value: &str) -> String {
        let mut out = String::from("\"");
        for ch in value.chars() {
            match ch {
                '"' | '$' | '`' | '\\' => {
                    out.push('\\');
                    out.push(ch);
                }
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }
}

#[cfg(target_family = "wasm")]
mod imp {
    use std::path::PathBuf;

    /// 一键接入步骤数。
    pub(crate) const STEP_COUNT: usize = 3;
    /// 步骤稳定键。
    pub(crate) const STEP_KEYS: [&str; STEP_COUNT] = ["skill", "cli", "status"];

    /// 可探测的常见 AI 工具（网页演示无本地目录，恒为空）。
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub(crate) enum AgentTool {
        /// Claude Code。
        ClaudeCode,
        /// Codex。
        Codex,
        /// Cursor。
        Cursor,
        /// OpenCode。
        OpenCode,
        /// Gemini / Antigravity。
        Gemini,
    }

    impl AgentTool {
        /// 固定展示顺序。
        pub(crate) const ALL: [Self; 5] = [
            Self::ClaudeCode,
            Self::Codex,
            Self::Cursor,
            Self::OpenCode,
            Self::Gemini,
        ];

        /// 界面徽标文案。
        pub(crate) const fn label(self) -> &'static str {
            match self {
                Self::ClaudeCode => "Claude Code",
                Self::Codex => "Codex",
                Self::Cursor => "Cursor",
                Self::OpenCode => "OpenCode",
                Self::Gemini => "Gemini / Antigravity",
            }
        }
    }

    /// 环境探测结果。
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub(crate) struct AgentEnvInfo {
        /// 本机已安装的 AI 工具。
        pub(crate) tools: Vec<AgentTool>,
        /// 是否已存在 `~/.skillsbase/skills`。
        pub(crate) skillsbase: bool,
        /// 可用的 fullfold-cli 路径。
        pub(crate) cli_path: Option<PathBuf>,
        /// 用户命令目录里的 CLI 安装路径。
        pub(crate) installed_cli: Option<PathBuf>,
        /// fullfold 技能是否已安装。
        pub(crate) skill_installed: bool,
    }

    /// 单步结果。
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) enum StepState {
        /// 尚未开始。
        Pending,
        /// 成功。
        Ok,
        /// 失败（含清晰原因）。
        Failed(String),
    }

    impl StepState {
        /// 是否成功。
        pub(crate) fn is_ok(&self) -> bool {
            matches!(self, Self::Ok)
        }
    }

    /// 一键接入上下文。
    #[derive(Clone, Debug)]
    pub(crate) struct AgentSetupContext;

    impl AgentSetupContext {
        /// 网页演示不可用。
        pub(crate) fn from_current() -> Option<Self> {
            None
        }
    }

    /// 一键接入执行结果。
    #[derive(Clone, Debug)]
    pub(crate) struct AgentRunResult {
        /// 步骤结果。
        pub(crate) outcomes: Vec<(usize, StepState)>,
        /// 失败步骤。
        pub(crate) failed_step: Option<usize>,
        /// 失败原因。
        pub(crate) failure: Option<String>,
        /// 是否就绪。
        pub(crate) ready: bool,
        /// 环境信息。
        pub(crate) env: AgentEnvInfo,
        /// 图库路径。
        pub(crate) library_path: Option<String>,
    }

    /// 重新自检结果。
    #[derive(Clone, Debug)]
    pub(crate) struct AgentProbeReport {
        /// 环境信息。
        pub(crate) env: AgentEnvInfo,
        /// 自检结果。
        pub(crate) status: Result<String, String>,
        /// 是否就绪。
        pub(crate) ready: bool,
    }

    /// 仅桌面端可安装。
    pub(crate) fn probe_local(_ctx: &AgentSetupContext) -> AgentEnvInfo {
        AgentEnvInfo::default()
    }

    /// 仅桌面端可执行。
    pub(crate) fn run_steps(_ctx: &AgentSetupContext, _start_step: usize) -> AgentRunResult {
        AgentRunResult {
            outcomes: Vec::new(),
            failed_step: Some(0),
            failure: Some("网页演示暂不支持安装 Agent 技能".to_string()),
            ready: false,
            env: AgentEnvInfo::default(),
            library_path: None,
        }
    }

    /// 仅桌面端可自检。
    pub(crate) fn probe_agent(_ctx: &AgentSetupContext) -> AgentProbeReport {
        AgentProbeReport {
            env: AgentEnvInfo::default(),
            status: Err("网页演示暂不支持安装 Agent 技能".to_string()),
            ready: false,
        }
    }
}

pub(crate) use imp::*;

#[cfg(all(test, not(target_family = "wasm")))]
#[path = "../../tests/unit/agent_setup_tests.rs"]
mod agent_setup_tests;
