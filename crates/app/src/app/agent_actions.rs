//! 设置 › Agent 技能页动作：环境探测、一键安装 / 续装、重新自检与写权限确认。
//!
//! 界面层只更新状态与调用这些方法；实际文件系统 / 软链 / 子进程工作全部在
//! `platform::agent_setup`，不在界面线程直接操作。

use crate::platform::agent_setup::{AgentProbeReport, AgentRunResult, StepState, STEP_COUNT};
use crate::*;
use std::time::Duration;

impl AppView {
    /// 进入 Agent 页签时发起一次后台检测（顶部显示「检测中…」）。
    pub(crate) fn enter_agent_settings(&mut self, cx: &mut Context<Self>) {
        if self.window_controls.agent.busy || self.window_controls.agent.checking {
            return;
        }
        self.window_controls.agent.probed = true;
        self.recheck_agent_setup(cx);
    }

    /// 「重新自检」：探测本机工具并在已安装时真实拉起 `fullfold-cli status --json`。
    pub(crate) fn recheck_agent_setup(&mut self, cx: &mut Context<Self>) {
        if self.window_controls.agent.busy || self.window_controls.agent.checking {
            return;
        }
        self.window_controls.agent.checking = true;
        cx.notify();
        #[cfg(not(target_family = "wasm"))]
        {
            let Some(ctx) = crate::platform::agent_setup::AgentSetupContext::from_current()
            else {
                self.window_controls.agent.checking = false;
                self.window_controls.agent.failure = Some("无法定位当前用户目录".to_string());
                self.window_controls.agent.failed_step = Some(0);
                cx.notify();
                return;
            };
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(80)).await;
                let report = cx
                    .background_executor()
                    .spawn(async move { crate::platform::agent_setup::probe_agent(&ctx) })
                    .await;
                let _ = this.update(cx, |app, cx| app.apply_agent_probe(report, cx));
            })
            .detach();
        }
        #[cfg(target_family = "wasm")]
        {
            let report = crate::platform::agent_setup::probe_agent(
                &crate::platform::agent_setup::AgentSetupContext,
            );
            self.apply_agent_probe(report, cx);
        }
    }

    fn apply_agent_probe(&mut self, report: AgentProbeReport, cx: &mut Context<Self>) {
        let agent = &mut self.window_controls.agent;
        agent.checking = false;
        agent.probed = true;
        agent.env = report.env;
        agent.ready = report.ready;
        let status_reason = report.status.as_ref().err().cloned();
        agent.library_path = report.status.as_ref().ok().cloned();
        if report.ready {
            agent.steps = std::array::from_fn(|_| StepState::Ok);
            agent.failed_step = None;
            agent.failure = None;
        } else {
            let env = agent.env.clone();
            agent.steps[0] = if env.skill_installed {
                StepState::Ok
            } else {
                StepState::Pending
            };
            agent.steps[1] = if env.installed_cli.is_some() {
                StepState::Ok
            } else {
                StepState::Pending
            };
            agent.steps[2] = StepState::Pending;
            if env.skill_installed {
                // 技能已装时保留 status --json 的真实失败原因，供界面显示并支持按步重试。
                agent.failed_step = Some(if env.installed_cli.is_none() { 1 } else { 2 });
                agent.failure = status_reason;
            } else {
                agent.failed_step = None;
                agent.failure = None;
            }
        }
        cx.notify();
    }

    /// 「一键安装并配置」（`from_step = 0`）或「重试此步」（失败步骤索引）。
    pub(crate) fn start_agent_setup(&mut self, from_step: usize, cx: &mut Context<Self>) {
        if self.window_controls.agent.busy || self.window_controls.agent.checking {
            return;
        }
        let start = from_step.min(STEP_COUNT - 1);
        {
            let agent = &mut self.window_controls.agent;
            if start == 0 {
                for state in &mut agent.steps {
                    *state = StepState::Pending;
                }
            } else {
                agent.steps[start] = StepState::Pending;
            }
            agent.failed_step = None;
            agent.failure = None;
            agent.ready = false;
            agent.busy = true;
            agent.confirm_write = false;
        }
        // 一键接入即开启只读 CLI 访问（写入权限仍由独立开关控制，默认关）。
        if !self.settings.cli_enabled {
            self.settings.cli_enabled = true;
            self.save_preferences();
        }
        cx.notify();
        #[cfg(not(target_family = "wasm"))]
        {
            let Some(ctx) = crate::platform::agent_setup::AgentSetupContext::from_current()
            else {
                self.apply_agent_run(
                    start,
                    AgentRunResult {
                        outcomes: vec![(start, StepState::Failed("无法定位当前用户目录".to_string()))],
                        failed_step: Some(start),
                        failure: Some("无法定位当前用户目录".to_string()),
                        ready: false,
                        env: Default::default(),
                        library_path: None,
                    },
                    cx,
                );
                return;
            };
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move { crate::platform::agent_setup::run_steps(&ctx, start) })
                    .await;
                let _ = this.update(cx, |app, cx| app.apply_agent_run(start, result, cx));
            })
            .detach();
        }
        #[cfg(target_family = "wasm")]
        {
            let result = crate::platform::agent_setup::run_steps(
                &crate::platform::agent_setup::AgentSetupContext,
                start,
            );
            self.apply_agent_run(start, result, cx);
        }
    }

    fn apply_agent_run(&mut self, start: usize, result: AgentRunResult, cx: &mut Context<Self>) {
        let agent = &mut self.window_controls.agent;
        agent.busy = false;
        agent.probed = true;
        agent.env = result.env;
        for (step, state) in result.outcomes {
            if step < STEP_COUNT {
                agent.steps[step] = state;
            }
        }
        agent.failed_step = result.failed_step;
        agent.failure = result.failure.clone();
        if result.library_path.is_some() {
            agent.library_path = result.library_path.clone();
        }
        let _ = start;
        let all_ok = agent.steps.iter().all(StepState::is_ok);
        agent.ready = result.ready && all_ok;
        if agent.ready {
            agent.failed_step = None;
            agent.failure = None;
            self.show_notice(crate::i18n::t("自检通过，Agent 已就绪").to_string());
        } else if result.failure.is_some() {
            agent.advanced_open = true;
        }
        cx.notify();
    }

    /// 「允许 Agent 写入资料库」开关：关闭立即生效；开启前先展开温和确认条。
    pub(crate) fn request_agent_write_toggle(&mut self, cx: &mut Context<Self>) {
        if self.settings.cli_write_enabled {
            self.settings.cli_write_enabled = false;
            self.window_controls.agent.confirm_write = false;
            self.save_preferences();
            self.show_notice(crate::i18n::t("已恢复只读").to_string());
            cx.notify();
        } else {
            self.window_controls.agent.confirm_write = true;
            cx.notify();
        }
    }

    /// 确认条结果：允许写入即开启并落盘；取消只收起确认条。
    pub(crate) fn confirm_agent_write(&mut self, allow: bool, cx: &mut Context<Self>) {
        self.window_controls.agent.confirm_write = false;
        if allow && !self.settings.cli_write_enabled {
            self.settings.cli_write_enabled = true;
            self.save_preferences();
            self.show_notice(crate::i18n::t("已允许 Agent 写入当前本地图库").to_string());
        }
        cx.notify();
    }
}
