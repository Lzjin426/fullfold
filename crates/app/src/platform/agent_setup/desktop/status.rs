//! 桌面端 Agent 一键接入：连通自检子进程与顺序步骤编排。

use std::path::Path;
use std::time::Duration;

use crate::platform::process::{self, CaptureError};

use super::install::{configure_cli, install_skill};
use super::{
    installed_cli_path, probe_local, AgentProbeReport, AgentRunResult, AgentSetupContext,
    StepState, STEP_COUNT,
};

#[cfg(windows)]
fn status_command(cli: &Path) -> process::ProcessCommand {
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
fn status_command(cli: &Path) -> process::ProcessCommand {
    let mut cmd = process::new_command(cli);
    cmd.args(["status", "--json"]);
    cmd
}

/// 步骤 3：真实拉起 `fullfold-cli status --json` 并校验 `ok` 与图库路径。
pub(super) fn run_status(ctx: &AgentSetupContext, cli: &Path) -> Result<String, String> {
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
