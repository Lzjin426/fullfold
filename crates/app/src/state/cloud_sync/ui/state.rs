//! 云同步设置页场景状态机：返回栈、保存/断开联动、配对码倒计时与二次确认按键裁决。

use fullfold_core::sync::{SyncPhase, SyncProgress};

use super::super::config::CloudConnectionConfig;
use super::super::selfhost::PairingCodeView;
use super::deploy::DeployProgress;
use super::form::CloudSyncFormDraft;
use super::scope::CloudScopeState;
use super::CloudSyncScene;

/// 已发起保存/配对，等待新连接快照落地。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingSave {
    /// 发起前当前连接 ID（用于判定新连接是否真正写入）。
    pub baseline_connection_id: Option<String>,
}

/// 配对码倒计时展示。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairingCountdown {
    /// 尚未生成。
    Hidden,
    /// 有效期内，剩余秒数（向上取整）。
    Active {
        /// 剩余秒数。
        remaining_secs: u64,
    },
    /// 已过期。
    Expired,
}

/// 计算配对码倒计时状态。
pub fn pairing_countdown(now_ms: i64, view: Option<&PairingCodeView>) -> PairingCountdown {
    let Some(view) = view else {
        return PairingCountdown::Hidden;
    };
    if now_ms >= view.expires_at_ms {
        return PairingCountdown::Expired;
    }
    let remaining_ms = view.expires_at_ms.saturating_sub(now_ms);
    PairingCountdown::Active {
        remaining_secs: ((remaining_ms + 999) / 1000).max(1) as u64,
    }
}

/// 剩余时间文案（`09:58`）。
pub fn format_pairing_countdown(remaining_secs: u64) -> String {
    let minutes = remaining_secs / 60;
    let seconds = remaining_secs % 60;
    format!("{minutes:02}:{seconds:02}")
}

/// 二次确认弹层按键裁决。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudConfirmKeyAction {
    /// 不处理。
    Ignore,
    /// 取消关闭。
    Cancel,
    /// 在取消/确认之间切换焦点。
    ToggleFocus,
    /// 执行确认。
    Confirm,
}

/// 断开连接确认层的按键裁决：默认焦点取消，回车不误断开。
pub fn cloud_confirm_key_action(
    key: &str,
    is_held: bool,
    has_modifier: bool,
    confirm_focused: bool,
) -> CloudConfirmKeyAction {
    if is_held || has_modifier {
        return CloudConfirmKeyAction::Ignore;
    }
    match key {
        "escape" => CloudConfirmKeyAction::Cancel,
        "tab" | "left" | "right" => CloudConfirmKeyAction::ToggleFocus,
        "enter" | "return" | "space" => {
            if confirm_focused {
                CloudConfirmKeyAction::Confirm
            } else {
                CloudConfirmKeyAction::Cancel
            }
        }
        _ => CloudConfirmKeyAction::Ignore,
    }
}

/// Esc 分层目标：弹层优先、其次返回上一页、最后才关闭设置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudEscapeTarget {
    /// 取消断开确认。
    CancelDisconnect,
    /// 关闭设备与配对码弹层。
    CloseDevices,
    /// 关闭版本历史弹层。
    CloseHistory,
    /// 返回上一场景（表单/返回当前存储）。
    BackScene,
    /// 关闭设置弹窗。
    CloseSettings,
}

/// 纯判定当前 Esc 该退哪一层。
pub fn cloud_escape_target(
    confirm_open: bool,
    devices_open: bool,
    history_open: bool,
    can_back: bool,
) -> CloudEscapeTarget {
    if confirm_open {
        CloudEscapeTarget::CancelDisconnect
    } else if devices_open {
        CloudEscapeTarget::CloseDevices
    } else if history_open {
        CloudEscapeTarget::CloseHistory
    } else if can_back {
        CloudEscapeTarget::BackScene
    } else {
        CloudEscapeTarget::CloseSettings
    }
}

/// 快照落地后 UI 应执行的场景调整。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotUiAction {
    /// 无需调整。
    None,
    /// 新连接保存成功，切回运行态。
    FinishedSave,
    /// 连接已断开，清空表单回到初始接入。
    ResetDisconnected,
    /// 首次刷新发现已连接，从初始接入进入运行态。
    EnterRunning,
}

/// 云同步设置页的界面子状态（纯内存）。
#[derive(Clone, Debug)]
pub struct CloudSyncUiState {
    /// 当前场景。
    pub scene: CloudSyncScene,
    stack: Vec<CloudSyncScene>,
    drafts: Vec<CloudSyncFormDraft>,
    /// 部署向导进度/暂停状态。
    pub deploy: DeployProgress,
    /// 部署进度定时器代次。
    pub deploy_tick_generation: u64,
    /// 初始接入页是否展开「连接已有自部署服务器」。
    pub start_expanded: bool,
    /// 断开确认弹层是否打开。
    pub confirm_disconnect: bool,
    /// 断开确认弹层焦点是否在危险按钮（默认 false → 取消）。
    pub confirm_focused: bool,
    /// 版本历史占位弹层是否打开。
    pub history_open: bool,
    /// 已发起保存/配对，等待新连接快照。
    pub pending_save: Option<PendingSave>,
    /// 自部署密钥表单等待健康检查结果时记录的表单指纹。
    pub health_pending: Option<u64>,
    /// 点击复制连接密钥后，等显式揭示结果回来再写入剪贴板。
    pub copy_key_after_reveal: bool,
    /// 设备弹层是否正在生成配对码。
    pub pairing_generating: bool,
    /// 生成配对码请求代次（关闭弹层/回包/超时后旧看门狗失效）。
    pub pairing_generate_serial: u64,
    /// 配对码是否刚复制。
    pub copied_pairing: bool,
    /// 连接密钥是否刚复制。
    pub copied_key: bool,
    /// 配对码倒计时定时器代次。
    pub pairing_tick_generation: u64,
}

impl Default for CloudSyncUiState {
    fn default() -> Self {
        Self::new()
    }
}

impl CloudSyncUiState {
    /// 构造初始态（未连接 Start）。
    pub fn new() -> Self {
        Self {
            scene: CloudSyncScene::Start,
            stack: Vec::new(),
            drafts: Vec::new(),
            deploy: DeployProgress::default(),
            deploy_tick_generation: 0,
            start_expanded: false,
            confirm_disconnect: false,
            confirm_focused: false,
            history_open: false,
            pending_save: None,
            health_pending: None,
            copy_key_after_reveal: false,
            pairing_generating: false,
            pairing_generate_serial: 0,
            copied_pairing: false,
            copied_key: false,
            pairing_tick_generation: 0,
        }
    }

    /// 进入设置 › 云同步时复位：清空旧表单/测试/弹层并落在运行态或初始接入。
    pub fn reset_for_entry(&mut self, connected: bool) {
        *self = Self::new();
        self.scene = if connected {
            CloudSyncScene::Running
        } else {
            CloudSyncScene::Start
        };
    }

    /// 离开云同步页/关闭设置时清空表单与弹层（密钥不留在内存界面状态）。
    pub fn reset_on_close(&mut self) {
        *self = Self::new();
    }

    /// 换库时复位界面状态。
    pub fn reset_for_library(&mut self) {
        *self = Self::new();
    }

    /// 返回栈里的上一场景（只读）。
    pub fn stack(&self) -> &[CloudSyncScene] {
        &self.stack
    }

    /// 跳转到指定场景（记录返回栈）。
    pub fn navigate(&mut self, scene: CloudSyncScene) {
        if self.scene == scene {
            return;
        }
        if scene == CloudSyncScene::Start {
            self.pause_deploy_for_leave();
        }
        if scene == CloudSyncScene::DevicesPairing {
            if self.scene != CloudSyncScene::Running {
                return;
            }
            self.stack.push(self.scene);
            self.scene = scene;
            self.copied_key = false;
            self.copied_pairing = false;
            self.pairing_generating = false;
            return;
        }
        self.stack.push(self.scene);
        self.scene = scene;
        self.confirm_disconnect = false;
        self.history_open = false;
    }

    /// 返回上一场景；没有上一页返回 false（由调用方决定关闭设置）。
    pub fn back(&mut self) -> bool {
        if self.scene == CloudSyncScene::DevicesPairing {
            return self.close_devices();
        }
        self.pause_deploy_for_leave();
        let Some(prev) = self.stack.pop() else {
            return false;
        };
        self.scene = prev;
        self.health_pending = None;
        self.copied_key = false;
        self.copied_pairing = false;
        true
    }

    /// 是否可返回当前存储（连接态下从运行态进入 Start 及其子页）。
    pub fn can_back_to_current(&self, connected: bool) -> bool {
        connected && self.scene == CloudSyncScene::Start && self.stack.contains(&CloudSyncScene::Running)
    }

    /// 是否有可返回的上一场景（Esc 退栈用；不含弹层）。
    pub fn can_back_scene(&self) -> bool {
        self.scene.is_form()
            && !self.stack.is_empty()
            || self.scene == CloudSyncScene::Start && !self.stack.is_empty()
    }

    /// 当前表单场景（非表单返回 None）。
    pub fn form_scene(&self) -> Option<CloudSyncScene> {
        self.scene.form_slot()
    }

    /// 读取当前场景对应的草稿。
    pub fn current_draft(&self) -> Option<&CloudSyncFormDraft> {
        self.draft(self.scene)
    }

    /// 读取当前场景对应的可变草稿。
    pub fn current_draft_mut(&mut self) -> Option<&mut CloudSyncFormDraft> {
        self.draft_mut(self.scene)
    }

    /// 读取指定场景的草稿。
    pub fn draft(&self, scene: CloudSyncScene) -> Option<&CloudSyncFormDraft> {
        self.drafts.iter().find(|draft| draft.scene == scene)
    }

    /// 读取指定场景的可变草稿。
    pub fn draft_mut(&mut self, scene: CloudSyncScene) -> Option<&mut CloudSyncFormDraft> {
        self.drafts.iter_mut().find(|draft| draft.scene == scene)
    }

    /// 确保指定表单场景有草稿并返回可变引用。
    pub fn ensure_draft(&mut self, scene: CloudSyncScene) -> Option<&mut CloudSyncFormDraft> {
        if !scene.is_form() {
            return None;
        }
        if !self.drafts.iter().any(|draft| draft.scene == scene) {
            self.drafts.push(CloudSyncFormDraft::new(scene));
        }
        self.draft_mut(scene)
    }

    /// 用给定草稿替换同场景草稿（更新凭据回填用）。
    pub fn replace_draft(&mut self, draft: CloudSyncFormDraft) {
        let scene = draft.scene;
        self.drafts.retain(|existing| existing.scene != scene);
        self.drafts.push(draft);
    }

    /// 编辑字段；返回是否实际变化（失败时字段无变化）。
    pub fn edit_field(&mut self, index: usize, value: &str) -> bool {
        let scene = self.scene;
        let changed = match self.draft_mut(scene) {
            Some(draft) => draft.set_field(index, value),
            None => return false,
        };
        if changed {
            if scene == CloudSyncScene::DeployWizard {
                self.deploy.reset_on_token_edit();
                self.deploy_tick_generation = self.deploy_tick_generation.wrapping_add(1);
            } else {
                self.health_pending = None;
            }
        }
        changed
    }

    /// 切换当前表单密钥可见性。
    pub fn toggle_secret(&mut self) -> bool {
        let Some(draft) = self.current_draft_mut() else {
            return false;
        };
        draft.toggle_secret();
        true
    }

    /// 从运行态进入「更换存储」初始接入页。
    pub fn enter_change_storage(&mut self) {
        self.navigate(CloudSyncScene::Start);
    }

    /// 从运行态「更新凭据」回到对应表单（保留地址字段，密钥留空）。
    pub fn enter_repair(&mut self, connection: &CloudConnectionConfig) -> Option<CloudSyncScene> {
        let draft = CloudSyncFormDraft::for_repair(connection)?;
        let scene = draft.scene;
        self.replace_draft(draft);
        self.stack.clear();
        self.stack.push(CloudSyncScene::Running);
        self.stack.push(CloudSyncScene::Start);
        self.scene = scene;
        self.health_pending = None;
        self.pending_save = None;
        self.confirm_disconnect = false;
        self.history_open = false;
        Some(scene)
    }

    /// 打开设备与配对码弹层（仅从运行态）。
    pub fn open_devices(&mut self) -> bool {
        if self.scene != CloudSyncScene::Running {
            return false;
        }
        self.stack.push(CloudSyncScene::Running);
        self.scene = CloudSyncScene::DevicesPairing;
        self.copied_key = false;
        self.copied_pairing = false;
        self.pairing_generating = false;
        self.copy_key_after_reveal = false;
        self.bump_pairing_tick();
        self.bump_pairing_generate_serial();
        true
    }

    /// 关闭设备与配对码弹层，回到运行态。
    pub fn close_devices(&mut self) -> bool {
        if self.scene != CloudSyncScene::DevicesPairing {
            return false;
        }
        let prev = self.stack.pop().unwrap_or(CloudSyncScene::Running);
        self.scene = prev;
        self.copied_key = false;
        self.copied_pairing = false;
        self.pairing_generating = false;
        self.copy_key_after_reveal = false;
        self.bump_pairing_tick();
        self.bump_pairing_generate_serial();
        true
    }

    /// 设备与配对码弹层是否打开。
    pub fn devices_open(&self) -> bool {
        self.scene == CloudSyncScene::DevicesPairing
    }

    /// 打开断开确认弹层（默认聚焦取消）。
    pub fn open_disconnect_confirm(&mut self) {
        self.confirm_disconnect = true;
        self.confirm_focused = false;
    }

    /// 关闭断开确认弹层。
    pub fn close_disconnect_confirm(&mut self) {
        self.confirm_disconnect = false;
        self.confirm_focused = false;
    }

    /// 新连接保存成功：清空表单/部署/弹层并进入首次选择页（各入口统一走这里）。
    pub fn finish_save(&mut self) {
        self.pending_save = None;
        self.drafts.clear();
        self.deploy = DeployProgress::default();
        self.deploy_tick_generation = self.deploy_tick_generation.wrapping_add(1);
        self.stack.clear();
        self.scene = CloudSyncScene::ScopeChoose;
        self.confirm_disconnect = false;
        self.history_open = false;
        self.health_pending = None;
        self.pairing_generating = false;
        self.copied_key = false;
        self.copied_pairing = false;
        self.copy_key_after_reveal = false;
        self.bump_pairing_tick();
        self.bump_pairing_generate_serial();
    }

    /// 根据最新连接快照调整场景（纯逻辑，AppView 副作用由调用方完成）。
    pub fn on_snapshot_connection(
        &mut self,
        connection_id: Option<&str>,
        trigger_is_refresh: bool,
        trigger_is_disconnect: bool,
    ) -> SnapshotUiAction {
        if let Some(pending) = self.pending_save.clone() {
            if connection_id.is_some_and(|id| Some(id) != pending.baseline_connection_id.as_deref())
            {
                self.finish_save();
                return SnapshotUiAction::FinishedSave;
            }
        }
        if connection_id.is_none() {
            let viewing_connected = matches!(
                self.scene,
                CloudSyncScene::Running | CloudSyncScene::DevicesPairing
            ) || self.stack.contains(&CloudSyncScene::Running);
            if trigger_is_disconnect || viewing_connected {
                self.reset_for_entry(false);
                return SnapshotUiAction::ResetDisconnected;
            }
            return SnapshotUiAction::None;
        }
        if trigger_is_refresh
            && self.scene == CloudSyncScene::Start
            && self.stack.is_empty()
            && self.pending_save.is_none()
        {
            self.scene = CloudSyncScene::Running;
            return SnapshotUiAction::EnterRunning;
        }
        SnapshotUiAction::None
    }

    /// 进入设置 › 云同步时按连接与范围阶段落位（旧库已开始→运行态；新连接未开始→选择/稍后页）。
    pub fn reset_for_entry_with_scope(&mut self, connected: bool, scope: &CloudScopeState) {
        *self = Self::new();
        self.scene = if connected {
            scope.entry_scene()
        } else {
            CloudSyncScene::Start
        };
    }

    /// 刷新快照落地后按真实范围门修正首次进入场景：新连接未开始/稍后设置不得误留在运行态；
    /// 旧库已 `Started` 保持运行态不被强制打断。返回是否改写场景。
    pub fn apply_scope_gate(&mut self, connected: bool, scope: &CloudScopeState) -> bool {
        if !connected
            || self.scene != CloudSyncScene::Running
            || !self.stack.is_empty()
            || scope.started()
        {
            return false;
        }
        self.scene = scope.entry_scene();
        true
    }

    /// 保存/配对失败：停止等待并把失败原因写回当前表单。
    pub fn fail_pending_save(&mut self, message: String) {
        self.pending_save = None;
        if let Some(draft) = self.current_draft_mut() {
            draft.fail(message);
        }
    }

    /// 配对失败：停止等待并写回配对表单。
    pub fn fail_pair(&mut self, message: String) {
        self.pending_save = None;
        if let Some(draft) = self.draft_mut(CloudSyncScene::SelfHostedPairForm) {
            draft.fail(message);
        }
    }

    /// 离开部署向导或设置页时暂停部署并停止本地记时。
    pub fn pause_deploy_for_leave(&mut self) {
        if self.deploy.is_running() {
            self.deploy.pause();
            self.deploy_tick_generation = self.deploy_tick_generation.wrapping_add(1);
        }
    }

    /// 刷新配对码倒计时定时器代次（旧回调失效）。
    pub fn bump_pairing_tick(&mut self) -> u64 {
        self.pairing_tick_generation = self.pairing_tick_generation.wrapping_add(1);
        self.pairing_tick_generation
    }

    /// 刷新生成配对码请求代次（关闭弹层/回包/超时后旧看门狗失效）。
    pub fn bump_pairing_generate_serial(&mut self) -> u64 {
        self.pairing_generate_serial = self.pairing_generate_serial.wrapping_add(1);
        self.pairing_generate_serial
    }

    /// 刷新部署进度定时器代次（旧回调失效）。
    pub fn bump_deploy_tick(&mut self) -> u64 {
        self.deploy_tick_generation = self.deploy_tick_generation.wrapping_add(1);
        self.deploy_tick_generation
    }

    /// 当前 Esc 应退的目标。
    pub fn escape_target(&self) -> CloudEscapeTarget {
        cloud_escape_target(
            self.confirm_disconnect,
            self.devices_open(),
            self.history_open,
            self.can_back_scene(),
        )
    }

}

/// 超限跳过提示文案（与核心摘要共用同一真相源）。
pub fn oversize_notice(count: usize) -> String {
    fullfold_core::sync::oversize_notice(count)
}

/// 字节数格式化为 `X.X MB`（1 MiB = 1024*1024）。
pub fn format_progress_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

/// 同步运行态详情行文案（真实进度；未知总量时只显示已扫描计数）。
pub fn sync_progress_line(progress: &SyncProgress) -> String {
    match progress.phase {
        SyncPhase::Scanning => match progress.items_total {
            Some(total) => format!(
                "正在扫描本机图库… 已扫描 {}/{} 条",
                progress.items_scanned, total
            ),
            None => format!(
                "正在扫描本机图库… 已扫描 {} 条",
                progress.items_scanned
            ),
        },
        SyncPhase::Uploading => {
            let uploaded = progress
                .bytes_upload_total
                .map(|total| progress.bytes_uploaded.min(total))
                .unwrap_or(progress.bytes_uploaded);
            let mb = format_progress_mb(uploaded);
            match progress.objects_total {
                Some(total) => format!(
                    "正在上传 {}/{} · {}",
                    progress.objects_done, total, mb
                ),
                None => format!(
                    "正在上传 {} 个对象 · {}",
                    progress.objects_done, mb
                ),
            }
        }
        SyncPhase::Downloading => {
            if progress.objects_done > 0 {
                format!("正在读取云端变更… 已处理 {} 个对象", progress.objects_done)
            } else {
                "正在读取云端变更…".to_string()
            }
        }
        SyncPhase::Finalizing => "正在写入同步提交…".to_string(),
    }
}
