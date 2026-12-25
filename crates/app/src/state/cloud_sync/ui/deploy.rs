//! 云同步一键部署向导的进度/暂停/续跑状态机（由真实 bg 部署消息驱动）。
//!
//! 步骤由后台真实 `DeployStep` 决定，进度条与「已用 N 秒」按真实耗时持续推进且不设时间上限；
//! 只有后台 `CloudSyncDeployFinished(Ok)` 才由 AppView 切换运行态——本状态机从不伪造成功。

use fullfold_core::sync::DeployCheckpoint;

/// 部署第 1 步结束时间（秒；仅在没有真实后台步骤时的本地估算）。
pub const DEPLOY_STAGE_1_END: f32 = 3.0;
/// 部署第 2 步结束时间（秒）。
pub const DEPLOY_STAGE_2_END: f32 = 16.0;

/// 部署三步文案。
pub const DEPLOY_STEPS: [&str; 3] = [
    "验证账号和令牌",
    "创建存储并部署同步服务",
    "检查读写权限并连接本机",
];

/// 部署向导状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeployStatus {
    /// 尚未开始。
    Idle,
    /// 正在部署。
    Running,
    /// 已暂停（保留进度）。
    Paused,
    /// 失败（人话原因）并回到可重试状态。
    Failed(String),
}

/// 部署进度与暂停状态机（真实后台进度 + 无上限真实计时）。
#[derive(Clone, Debug, PartialEq)]
pub struct DeployProgress {
    /// 已进行真实秒数（无上限）。
    pub elapsed_secs: f32,
    /// 当前状态。
    pub status: DeployStatus,
    /// 后台真实步骤（0/1/2）；None 时回退到按 elapsed 推导（本地纯状态测试）。
    pub real_step: Option<u8>,
    /// 库外是否保留可续跑检查点（启动/打开库/暂停/失败后恢复「继续部署」）。
    pub has_checkpoint: bool,
    /// 是否存在待保存的部署结果（只重跑连接保存事务，不需重新输入令牌/请求 Cloudflare）。
    pub has_pending_save: bool,
    /// 最近一条真实进度描述（已脱敏；仅内存）。
    pub detail: Option<String>,
}

impl Default for DeployProgress {
    fn default() -> Self {
        Self {
            elapsed_secs: 0.0,
            status: DeployStatus::Idle,
            real_step: None,
            has_checkpoint: false,
            has_pending_save: false,
            detail: None,
        }
    }
}

impl DeployProgress {
    /// 开始/继续部署（失败后从 0 重来）。
    pub fn start(&mut self) {
        if self.status != DeployStatus::Paused
            && matches!(self.status, DeployStatus::Failed(_))
        {
            self.elapsed_secs = 0.0;
        }
        self.status = DeployStatus::Running;
    }

    /// 推进本地计时（仅 Running 时前进，不设时间上限；不改变真实步骤与状态完成）。
    pub fn tick(&mut self, dt_secs: f32) {
        if self.status == DeployStatus::Running {
            self.elapsed_secs += dt_secs.max(0.0);
        }
    }

    /// 暂停（保留已进行进度）。
    pub fn pause(&mut self) {
        if self.status == DeployStatus::Running {
            self.status = DeployStatus::Paused;
        }
    }

    /// 失败：记录原因并把进度归零，允许重试。
    pub fn fail(&mut self, message: impl Into<String>) {
        self.elapsed_secs = 0.0;
        self.status = DeployStatus::Failed(message.into());
        self.real_step = None;
        self.has_checkpoint = false;
        self.has_pending_save = false;
        self.detail = None;
    }

    /// 修改令牌后清空进度与反馈；若已有可续跑检查点则保留续跑判定。
    pub fn reset_on_token_edit(&mut self) {
        if self.has_checkpoint || self.has_pending_save {
            *self = Self {
                has_checkpoint: self.has_checkpoint,
                has_pending_save: self.has_pending_save,
                real_step: self.real_step,
                elapsed_secs: self.elapsed_secs,
                ..Self::default()
            };
        } else {
            *self = Self::default();
        }
    }

    /// 是否进行中。
    pub fn is_running(&self) -> bool {
        self.status == DeployStatus::Running
    }

    /// 进度条占比 0..<1：按真实步骤起跳、随时间渐近推进，运行中永不显示已完成（完成由切运行态清除）。
    pub fn fraction(&self) -> f32 {
        if self.elapsed_secs <= 0.0 && self.real_step.is_none() {
            return 0.0;
        }
        let step = self.stage() as f32;
        let elapsed = self.elapsed_secs.max(0.0);
        let within = 1.0 - (-elapsed / 18.0).exp();
        ((0.06 + step * 0.30) + within * 0.28).clamp(0.0, 0.97)
    }

    /// 进度文字：`已用 N 秒`（真实耗时，不封顶）。
    pub fn progress_label(&self) -> String {
        format!("已用 {} 秒", self.elapsed_secs.floor() as u32)
    }

    /// 当前步骤下标（0/1/2）：优先真实后台步骤；否则按 `<3`/`<16`/其余（本地估算）推导。
    pub fn stage(&self) -> usize {
        if let Some(step) = self.real_step {
            return (step as usize).min(2);
        }
        if self.elapsed_secs < DEPLOY_STAGE_1_END {
            0
        } else if self.elapsed_secs < DEPLOY_STAGE_2_END {
            1
        } else {
            2
        }
    }

    /// 指定步骤是否已完成。
    pub fn step_done(&self, index: usize) -> bool {
        index < self.stage()
    }

    /// 指定步骤是否为当前步骤。
    pub fn step_current(&self, index: usize) -> bool {
        index == self.stage()
    }

    /// 步骤右侧状态文案（完成 / 等待 / 进行中 / 已暂停 / 待开始）。
    pub fn step_label(&self, index: usize) -> &'static str {
        if index < self.stage() {
            "完成"
        } else if index > self.stage() {
            "等待"
        } else if self.status == DeployStatus::Running {
            "进行中"
        } else if self.status == DeployStatus::Paused || self.elapsed_secs > 0.0 {
            "已暂停"
        } else {
            "待开始"
        }
    }

    /// 主按钮文案：有进度/检查点时显示「继续部署」，否则「开始部署」。
    pub fn primary_label(&self) -> &'static str {
        if self.elapsed_secs > 0.0 || self.has_checkpoint || self.has_pending_save {
            "继续部署"
        } else {
            "开始部署"
        }
    }

    /// 主按钮是否可点（输入完整且不在运行中）。
    pub fn can_start(&self, token_non_empty: bool) -> bool {
        (token_non_empty || self.has_pending_save) && self.status != DeployStatus::Running
    }

    /// 失败反馈文案。
    pub fn failure(&self) -> Option<&str> {
        match &self.status {
            DeployStatus::Failed(message) => Some(message.as_str()),
            _ => None,
        }
    }

    /// 最近一条真实进度描述（脱敏，仅内存）。
    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }

    /// 运行中提示文案：优先真实进度描述，缺省时给出可理解的进行中说明（不含时间承诺）。
    pub fn running_note(&self) -> &str {
        self.detail
            .as_deref()
            .unwrap_or("正在部署，服务就绪后会自动在后台开始首次同步。")
    }

    /// 主按钮/启动页是否应走续跑（暂停中或存在库外检查点）。
    pub fn should_resume(&self) -> bool {
        self.has_checkpoint || self.has_pending_save || self.status == DeployStatus::Paused
    }

    /// 初始接入页「一键部署」按钮是否显示「继续部署」。
    pub fn shows_resume_on_start(&self) -> bool {
        self.should_resume() || self.elapsed_secs > 0.0
    }

    /// 应用真实后台进度消息（仅在 Running 时生效；不伪造完成）。
    pub fn apply_progress(&mut self, step: u8, elapsed_secs: f32, detail: String) {
        if self.status != DeployStatus::Running {
            return;
        }
        self.real_step = Some(step.min(2));
        self.elapsed_secs = self.elapsed_secs.max(elapsed_secs.max(0.0));
        self.detail = Some(detail);
    }

    /// 应用后台暂停确认（检查点已落盘，可续跑）。
    pub fn apply_paused(&mut self) {
        if matches!(self.status, DeployStatus::Failed(_)) {
            return;
        }
        self.status = DeployStatus::Paused;
        self.has_checkpoint = true;
    }

    /// 应用后台失败结果（人话错误 + 是否保留检查点）。
    pub fn apply_finished_error(&mut self, message: String, has_checkpoint: bool) {
        self.apply_finished_error_status(message, has_checkpoint, false);
    }

    /// 应用后台失败结果（含是否存在待保存部署结果，决定空令牌是否可继续保存）。
    pub fn apply_finished_error_status(
        &mut self,
        message: String,
        has_checkpoint: bool,
        pending_save: bool,
    ) {
        self.fail(message);
        self.has_checkpoint = has_checkpoint;
        self.has_pending_save = pending_save;
    }

    /// 应用库外检查点加载结果（重启/重新进入设置时恢复续跑态）。
    pub fn apply_checkpoint(&mut self, checkpoint: Option<&DeployCheckpoint>) {
        self.apply_checkpoint_status(checkpoint, false);
    }

    /// 应用库外检查点加载结果（含系统钥匙串待保存项是否可恢复）。
    pub fn apply_checkpoint_status(
        &mut self,
        checkpoint: Option<&DeployCheckpoint>,
        pending_save: bool,
    ) {
        if self.status == DeployStatus::Running {
            return;
        }
        self.has_pending_save = pending_save;
        match checkpoint {
            Some(checkpoint) => {
                self.has_checkpoint = true;
                self.real_step = Some(checkpoint_stage(checkpoint));
                if self.status == DeployStatus::Idle {
                    self.status = DeployStatus::Paused;
                }
            }
            None => {
                self.has_checkpoint = pending_save;
                if pending_save {
                    if self.status == DeployStatus::Idle {
                        self.status = DeployStatus::Paused;
                    }
                } else if self.status == DeployStatus::Paused {
                    self.status = DeployStatus::Idle;
                    self.real_step = None;
                    self.detail = None;
                    self.elapsed_secs = 0.0;
                } else if self.status == DeployStatus::Idle {
                    self.real_step = None;
                }
            }
        }
    }
}

/// 检查点对应的后台步骤提示（0/1/2）。
fn checkpoint_stage(checkpoint: &DeployCheckpoint) -> u8 {
    if checkpoint.setup_done || checkpoint.worker_subdomain_enabled {
        2
    } else if checkpoint.account_id.is_some()
        || checkpoint.subdomain.is_some()
        || checkpoint.d1_database_id.is_some()
        || checkpoint.d1_migrated
        || checkpoint.r2_bucket.is_some()
        || checkpoint.r2_fallback
        || checkpoint.worker_uploaded
        || checkpoint.worker_url.is_some()
    {
        1
    } else {
        0
    }
}
