//! 网页演示（wasm）的 Agent 一键接入占位：无本地目录与子进程，仅保留同一套 API。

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
