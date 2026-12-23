//! 云同步 19 秒部署向导的本地进度与暂停状态机（纯逻辑；真实部署由 M4b2b 后台接入）。

/// 部署向导总时长（秒）。
pub const DEPLOY_TOTAL_SECONDS: f32 = 19.0;
/// 部署第 1 步结束时间（秒）。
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

/// 部署进度与暂停状态机（纯本地；真实部署由 M4b2b 后台接入）。
#[derive(Clone, Debug, PartialEq)]
pub struct DeployProgress {
    /// 已进行秒数（0..=19）。
    pub elapsed_secs: f32,
    /// 当前状态。
    pub status: DeployStatus,
}

impl Default for DeployProgress {
    fn default() -> Self {
        Self {
            elapsed_secs: 0.0,
            status: DeployStatus::Idle,
        }
    }
}

impl DeployProgress {
    /// 开始/继续部署（失败后从 0 重来）。
    pub fn start(&mut self) {
        if self.status != DeployStatus::Paused {
            if matches!(self.status, DeployStatus::Failed(_)) {
                self.elapsed_secs = 0.0;
            }
        }
        self.status = DeployStatus::Running;
    }

    /// 推进本地进度（仅 Running 时前进，封顶 19 秒）。
    pub fn tick(&mut self, dt_secs: f32) {
        if self.status == DeployStatus::Running {
            self.elapsed_secs = (self.elapsed_secs + dt_secs.max(0.0)).min(DEPLOY_TOTAL_SECONDS);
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
    }

    /// 修改令牌后清空进度与反馈。
    pub fn reset_on_token_edit(&mut self) {
        *self = Self::default();
    }

    /// 是否进行中。
    pub fn is_running(&self) -> bool {
        self.status == DeployStatus::Running
    }

    /// 进度条占比 0..=1。
    pub fn fraction(&self) -> f32 {
        (self.elapsed_secs / DEPLOY_TOTAL_SECONDS).clamp(0.0, 1.0)
    }

    /// 进度文字：`x / 19 秒`。
    pub fn progress_label(&self) -> String {
        format!("{} / 19 秒", self.elapsed_secs.floor() as u32)
    }

    /// 当前步骤下标（0/1/2）：<3 秒第 1 步，<16 秒第 2 步，其余第 3 步。
    pub fn stage(&self) -> usize {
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
        } else if self.elapsed_secs > 0.0 {
            "已暂停"
        } else {
            "待开始"
        }
    }

    /// 主按钮文案：有进度/运行中显示「继续部署」，否则「开始部署」。
    pub fn primary_label(&self) -> &'static str {
        if self.elapsed_secs > 0.0 {
            "继续部署"
        } else {
            "开始部署"
        }
    }

    /// 主按钮是否可点（输入完整且不在运行中）。
    pub fn can_start(&self, token_non_empty: bool) -> bool {
        token_non_empty && self.status != DeployStatus::Running
    }

    /// 失败反馈文案。
    pub fn failure(&self) -> Option<&str> {
        match &self.status {
            DeployStatus::Failed(message) => Some(message.as_str()),
            _ => None,
        }
    }
}
