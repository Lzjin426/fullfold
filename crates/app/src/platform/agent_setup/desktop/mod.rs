//! 桌面端 Agent 一键接入：类型、上下文、跨平台路径与只读探测。

use std::fs;
use std::path::{Path, PathBuf};

use crate::platform::caps;

mod install;
mod status;

pub(crate) use status::{probe_agent, run_steps};
#[cfg(test)]
pub(crate) use install::{ensure_unix_profile_path_for, merge_windows_path, select_unix_profile};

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
    /// 测试隔离用：把 Windows 用户 PATH 持久化重定向到该文件（生产为 `None`，走注册表）。
    pub(crate) user_path_store: Option<PathBuf>,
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
            user_path_store: None,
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
            user_path_store: None,
        }
    }

    /// 追加自检子进程环境变量（同名覆盖）。
    pub(crate) fn with_status_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.status_env.push((key.into(), value.into()));
        self
    }

    /// 测试用：显式开启 / 关闭用户 PATH 持久化（生产安装固定为开启）。
    /// Windows 下未指定隔离存储时自动改写到 app_data 内文件，绝不触碰真实注册表。
    pub(crate) fn with_persist_user_path(mut self, persist: bool) -> Self {
        self.persist_user_path = persist;
        #[cfg(windows)]
        if persist && self.user_path_store.is_none() {
            self.user_path_store = Some(self.app_data.join("user-path-store.txt"));
        }
        self
    }

    /// 测试隔离用：Windows 用户 PATH 改写重定向到隔离文件，避免触碰真实注册表。
    pub(crate) fn with_user_path_store(mut self, path: impl Into<PathBuf>) -> Self {
        self.user_path_store = Some(path.into());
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

pub(super) fn link_present(path: &Path) -> bool {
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

pub(super) fn resolve_cli(ctx: &AgentSetupContext) -> Option<PathBuf> {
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
