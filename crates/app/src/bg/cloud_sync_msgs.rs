//! 云同步后台任务（`Job::CloudSync`）与回传消息（`Msg::CloudSync`）的载荷枚举。
//!
//! 独立成文件避免膨胀 `bg/protocol.rs` 与 `bg/protocol_msgs.rs`；wasm 构建不编入。

use std::path::PathBuf;

use fullfold_core::sync::{
    ConflictChoice, ConflictDetail, ConflictResolution, DeployCheckpoint, HealthInfo, PairingCode,
    SyncCapacity, SyncProgress, SyncScope, VersionEntry, VersionPreview,
};

use crate::state::cloud_sync::{
    CloudConnectionConfig, CloudLibraryTarget, CloudSecret, CloudSyncUpdate,
};

/// 云同步后台任务集合。
pub enum CloudSyncJob {
    /// 刷新当前库连接/状态/日志/冲突（零网络请求）。
    CloudSyncRefresh {
        /// 图库目标（代次隔离）。
        target: CloudLibraryTarget,
    },
    /// 测试连接（按后端返回人话；不记录明文密钥）。
    CloudSyncTest {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 待测试的非密配置。
        config: CloudConnectionConfig,
        /// 待测试的凭据（仅内存传递）。
        secret: CloudSecret,
    },
    /// 保存连接配置与系统凭据，随后触发同步。
    CloudSyncSaveConnection {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 非密配置。
        config: CloudConnectionConfig,
        /// 凭据。
        secret: CloudSecret,
        /// 是否同步视频原文件。
        sync_videos: bool,
    },
    /// 手动立即同步（尊重暂停，重置退避）。
    CloudSyncSyncNow {
        /// 图库目标。
        target: CloudLibraryTarget,
    },
    /// 定时轻量检查（退避未到不请求；只检查远端 head，不扫描本地图库）。
    CloudSyncTick {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 是否前台触发（仅用于诊断与测试）。
        foreground: bool,
    },
    /// 自动同步（带待同步改动/启动全量标记；有改动时走全量同步）。
    CloudSyncAutoTick {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 是否前台触发（仅用于诊断与测试）。
        foreground: bool,
        /// 是否有待同步本地改动（有则直接走全量同步）。
        pending_local_change: bool,
        /// 是否强制全量（启动后首次自动追赶）。
        force_full: bool,
    },
    /// 退出时停止后台同步：取消在飞任务并有界等待线程退出。
    CloudSyncStop {
        /// 图库目标。
        target: CloudLibraryTarget,
    },
    /// 明确开始同步（按所选范围上传；唯一放行门）。
    CloudSyncStartScope {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 用户确认的范围选择。
        scope: SyncScope,
    },
    /// 「稍后设置」：记住勾选但不开始（零上传）。
    CloudSyncDeferScope {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 用户当前勾选。
        scope: SyncScope,
    },
    /// 查询容量统计与预计上传（只读；云端未知为 None）。
    CloudSyncCapacity {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 当前勾选范围。
        scope: SyncScope,
    },
    /// 修改同步开关 / 暂停 / 视频开关。
    CloudSyncSetOptions {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 自动同步开关。
        enabled: bool,
        /// 暂停开关。
        paused: bool,
        /// 视频同步开关。
        sync_videos: bool,
    },
    /// 断开连接（删本地配置与凭据，保留图库与云端数据）。
    CloudSyncDisconnect {
        /// 图库目标。
        target: CloudLibraryTarget,
    },
    /// 仅刷新冲突列表。
    CloudSyncConflicts {
        /// 图库目标。
        target: CloudLibraryTarget,
    },
    /// 读取冲突详情（记录全文 + 词级差异）。
    CloudSyncConflictDetail {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 冲突 ID。
        id: String,
    },
    /// 解决冲突并触发同步收敛。
    CloudSyncResolveConflict {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 冲突 ID。
        id: String,
        /// 用户选择。
        choice: ConflictChoice,
    },
    /// 撤销冲突解决（10 秒内）。
    CloudSyncUndoResolution {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 撤销令牌。
        token: String,
    },
    /// 读取版本历史（`remote = true` 走远端提交链）。
    CloudSyncHistory {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 是否访问远端提交链。
        remote: bool,
    },
    /// 只读预览某历史版本里当前文章的正文（不写盘、不改状态）。
    CloudSyncVersionPreview {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 目标提交哈希。
        commit: String,
        /// 条目 ID（由引擎在本地库定位目录）。
        item_id: String,
    },
    /// 恢复到指定历史版本。
    CloudSyncRestoreVersion {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 目标提交哈希。
        commit: String,
    },
    /// 按需下载指定条目的视频原文件。
    CloudSyncDownloadVideo {
        /// 图库目标。
        target: CloudLibraryTarget,
        /// 条目 ID。
        item_id: String,
    },
    /// 探测自部署服务端健康状态（`GET /v1/health`，无需鉴权、不写状态）。
    CloudSyncSelfHostedHealth {
        /// 图库目标（代次隔离）。
        target: CloudLibraryTarget,
        /// 服务根地址。
        url: String,
    },
    /// 用一次性配对码从已连接的自部署服务端换取连接密钥（成功仅经内存回传）。
    CloudSyncSelfHostedPair {
        /// 图库目标（代次隔离）。
        target: CloudLibraryTarget,
        /// 服务根地址。
        url: String,
        /// 一次性配对码（`qp_`，仅内存传递，绝不落盘/记录）。
        pairing_code: String,
    },
    /// 首次初始化自部署服务端（部署向导用；部署令牌仅内存传递，绝不落盘/记录）。
    CloudSyncSelfHostedSetup {
        /// 图库目标（代次隔离）。
        target: CloudLibraryTarget,
        /// 服务根地址。
        url: String,
        /// 部署令牌（`X-Setup-Token`，仅内存传递）。
        setup_token: String,
    },
    /// 为当前已连接的自部署服务端生成一次性配对码。
    CloudSyncCreatePairingCode {
        /// 图库目标（代次隔离）。
        target: CloudLibraryTarget,
    },
    /// 显式读取当前自部署连接密钥（仅用户主动操作时调用）。
    CloudSyncRevealConnectionKey {
        /// 图库目标（代次隔离）。
        target: CloudLibraryTarget,
    },
    /// 启动一键自部署（API 令牌仅内存传递，绝不落盘/记录）。
    CloudSyncDeployStart {
        /// 图库目标（代次隔离）。
        target: CloudLibraryTarget,
        /// Cloudflare API 令牌（仅内存传递，绝不落盘/记录）。
        token: String,
        /// 仅测试/受控注入 Cloudflare API 基址；正式入口恒为 None。
        api_base_override: Option<String>,
        /// 调用方持有的续跑检查点（无则后台从库外检查点加载）。
        previous_checkpoint: Option<DeployCheckpoint>,
    },
    /// 在安全边界暂停当前部署（保留检查点与内存 SETUP_TOKEN 供续跑）。
    CloudSyncDeployPause {
        /// 图库目标（代次隔离）。
        target: CloudLibraryTarget,
    },
    /// 继续暂停/中断后的部署（同会话可沿用内存令牌，重启后需重新提供 API 令牌）。
    CloudSyncDeployResume {
        /// 图库目标（代次隔离）。
        target: CloudLibraryTarget,
        /// 用户重新输入的 API 令牌；None 时仅在内存同目标会话中沿用。
        token: Option<String>,
        /// 仅测试/受控注入 Cloudflare API 基址；正式入口恒为 None。
        api_base_override: Option<String>,
    },
    /// 取消当前部署（切库/退出/放弃本次部署；静默清理内存令牌，不写失败状态）。
    CloudSyncDeployCancel {
        /// 图库目标（代次隔离）。
        target: CloudLibraryTarget,
    },
    /// 清除内存中的部署 API 令牌（输入框改动/离开向导；保留检查点与 SETUP_TOKEN）。
    CloudSyncDeployClearToken {
        /// 图库目标（代次隔离）。
        target: CloudLibraryTarget,
    },
    /// 读取库外部署检查点状态（App 启动/打开库/进入设置时恢复「继续部署」判定）。
    CloudSyncDeployLoad {
        /// 图库目标（代次隔离）。
        target: CloudLibraryTarget,
    },
}

impl CloudSyncJob {
    /// 所属图库目标（用于代次隔离与日志）。
    pub fn target(&self) -> &CloudLibraryTarget {
        match self {
            Self::CloudSyncRefresh { target }
            | Self::CloudSyncTest { target, .. }
            | Self::CloudSyncSaveConnection { target, .. }
            | Self::CloudSyncSyncNow { target }
            | Self::CloudSyncTick { target, .. }
            | Self::CloudSyncAutoTick { target, .. }
            | Self::CloudSyncStop { target }
            | Self::CloudSyncStartScope { target, .. }
            | Self::CloudSyncDeferScope { target, .. }
            | Self::CloudSyncCapacity { target, .. }
            | Self::CloudSyncSetOptions { target, .. }
            | Self::CloudSyncDisconnect { target }
            | Self::CloudSyncConflicts { target }
            | Self::CloudSyncConflictDetail { target, .. }
            | Self::CloudSyncResolveConflict { target, .. }
            | Self::CloudSyncUndoResolution { target, .. }
            | Self::CloudSyncHistory { target, .. }
            | Self::CloudSyncVersionPreview { target, .. }
            | Self::CloudSyncRestoreVersion { target, .. }
            | Self::CloudSyncDownloadVideo { target, .. }
            | Self::CloudSyncSelfHostedHealth { target, .. }
            | Self::CloudSyncSelfHostedPair { target, .. }
            | Self::CloudSyncSelfHostedSetup { target, .. }
            | Self::CloudSyncCreatePairingCode { target }
            | Self::CloudSyncRevealConnectionKey { target }
            | Self::CloudSyncDeployStart { target, .. }
            | Self::CloudSyncDeployPause { target }
            | Self::CloudSyncDeployResume { target, .. }
            | Self::CloudSyncDeployCancel { target }
            | Self::CloudSyncDeployClearToken { target }
            | Self::CloudSyncDeployLoad { target } => target,
        }
    }

    /// 是否为自部署控制类轻任务（健康检查/配对/初始化/生成配对码/揭示密钥）：
    /// 这些任务走独立短线程，不排在长同步之后，避免阻塞「显示/复制/生成配对码」。
    pub fn is_selfhost_control(&self) -> bool {
        matches!(
            self,
            Self::CloudSyncSelfHostedHealth { .. }
                | Self::CloudSyncSelfHostedPair { .. }
                | Self::CloudSyncSelfHostedSetup { .. }
                | Self::CloudSyncCreatePairingCode { .. }
                | Self::CloudSyncRevealConnectionKey { .. }
        )
    }

    /// 是否为一键部署专属任务（由独立部署线程处理，不占用普通同步通道）。
    pub fn is_deploy(&self) -> bool {
        matches!(
            self,
            Self::CloudSyncDeployStart { .. }
                | Self::CloudSyncDeployPause { .. }
                | Self::CloudSyncDeployResume { .. }
                | Self::CloudSyncDeployCancel { .. }
                | Self::CloudSyncDeployClearToken { .. }
                | Self::CloudSyncDeployLoad { .. }
        )
    }
}

/// 云同步后台回传消息集合。
pub enum CloudSyncMsg {
    /// 状态快照更新。
    CloudSyncSnapshot(CloudSyncUpdate),
    /// 同步真实进度（节流 ≤2 次/秒；完成后由快照清空）。
    CloudSyncProgress {
        /// 库代次。
        library_gen: u64,
        /// 当前进度快照。
        progress: SyncProgress,
    },
    /// 容量统计与预计上传结果（本地统计 + 云端已用，未知为 None）。
    CloudSyncCapacity {
        /// 库代次。
        library_gen: u64,
        /// 结果。
        result: Result<SyncCapacity, String>,
    },
    /// 连接测试结果（人话成功/失败）。
    CloudSyncTestResult {
        /// 库代次。
        library_gen: u64,
        /// 结果。
        result: Result<String, String>,
    },
    /// 冲突详情结果。
    CloudSyncConflictDetail {
        /// 库代次。
        library_gen: u64,
        /// 冲突 ID。
        id: String,
        /// 详情（不存在为 None）。
        result: Result<Option<ConflictDetail>, String>,
    },
    /// 冲突解决结果（含 10 秒撤销令牌）。
    CloudSyncResolveResult {
        /// 库代次。
        library_gen: u64,
        /// 冲突 ID。
        id: String,
        /// 结果。
        result: Result<ConflictResolution, String>,
    },
    /// 撤销冲突解决结果。
    CloudSyncUndoResult {
        /// 库代次。
        library_gen: u64,
        /// 撤销令牌。
        token: String,
        /// 是否撤销成功。
        result: Result<bool, String>,
    },
    /// 版本历史结果。
    CloudSyncHistory {
        /// 库代次。
        library_gen: u64,
        /// 是否来自远端。
        remote: bool,
        /// 结果。
        result: Result<Vec<VersionEntry>, String>,
    },
    /// 版本正文预览结果。
    CloudSyncVersionPreview {
        /// 库代次。
        library_gen: u64,
        /// 目标提交哈希。
        commit: String,
        /// 预览或人话错误。
        result: Result<Option<VersionPreview>, String>,
    },
    /// 恢复历史版本结果。
    CloudSyncRestoreResult {
        /// 库代次。
        library_gen: u64,
        /// 目标提交。
        commit: String,
        /// 摘要或错误。
        result: Result<String, String>,
    },
    /// 按需下载视频结果。
    CloudSyncVideoDownload {
        /// 库代次。
        library_gen: u64,
        /// 条目 ID。
        item_id: String,
        /// 本地路径（或错误）。
        result: Result<Option<PathBuf>, String>,
    },
    /// 自部署服务健康检查结果（成功携带 `ok/service/protocol/storage`）。
    CloudSyncSelfHostedHealth {
        /// 库代次。
        library_gen: u64,
        /// 检查的服务根地址。
        url: String,
        /// 健康信息或人话错误。
        result: Result<HealthInfo, String>,
    },
    /// 配对结果：成功返回连接密钥（仅由调用方写入系统凭据存储，不落非密文件/状态）。
    CloudSyncSelfHostedPair {
        /// 库代次。
        library_gen: u64,
        /// 配对的服务根地址。
        url: String,
        /// 连接密钥或人话错误。
        result: Result<String, String>,
    },
    /// 首次初始化结果：成功返回连接密钥（成功不保留部署令牌）。
    CloudSyncSelfHostedSetup {
        /// 库代次。
        library_gen: u64,
        /// 初始化后的服务根地址。
        url: String,
        /// 连接密钥或人话错误。
        result: Result<String, String>,
    },
    /// 生成一次性配对码结果。
    CloudSyncCreatePairingCode {
        /// 库代次。
        library_gen: u64,
        /// 配对码（含过期时间）或人话错误。
        result: Result<PairingCode, String>,
    },
    /// 显式揭示连接密钥结果（仅内存回传）。
    CloudSyncRevealConnectionKey {
        /// 库代次。
        library_gen: u64,
        /// 连接密钥明文或人话错误。
        result: Result<String, String>,
    },
    /// 部署进度（真实 phase/step 与脱敏描述，绝不含 API 令牌/SETUP_TOKEN/连接密钥）。
    CloudSyncDeployProgress {
        /// 库代次。
        library_gen: u64,
        /// 当前步骤（0=校验、1=准备资源、2=连接与初始化）。
        step: u8,
        /// 脱敏进度描述。
        detail: String,
        /// 本次执行已进行真实秒数（UI 原样展示，不设上限）。
        elapsed_secs: f32,
        /// 已确定的 Worker 基址。
        worker_url: Option<String>,
        /// 已确定的存储模式（`r2` 或 `do`）。
        storage: Option<String>,
    },
    /// 部署已在安全边界暂停（检查点已落盘，可续跑）。
    CloudSyncDeployPaused {
        /// 库代次。
        library_gen: u64,
    },
    /// 部署结束（成功仅由本消息确认；`Err` 为脱敏人话）。
    CloudSyncDeployFinished {
        /// 库代次。
        library_gen: u64,
        /// 成功摘要或人话错误（绝不含令牌/密钥）。
        result: Result<DeployFinishedInfo, String>,
        /// 失败后库外是否保留可续跑检查点。
        has_checkpoint: bool,
        /// 是否保留待保存的部署结果（仅重跑保存事务，不重新请求 Cloudflare）。
        pending_save: bool,
    },
    /// 库外部署检查点加载结果（供 UI 恢复「继续部署」与暂停态）。
    CloudSyncDeployCheckpoint {
        /// 库代次。
        library_gen: u64,
        /// 检查点（非密；无或损坏为 None）。
        checkpoint: Option<DeployCheckpoint>,
        /// 系统钥匙串中是否仍有可恢复的待保存连接结果。
        pending_save: bool,
    },
}

/// 部署成功摘要（供界面展示；不含连接密钥等任何敏感值）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeployFinishedInfo {
    /// Worker 基址。
    pub worker_url: String,
    /// 实际存储模式（`r2` 或 `do`）。
    pub storage: String,
}
