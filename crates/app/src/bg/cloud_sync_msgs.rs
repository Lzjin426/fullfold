//! 云同步后台任务（`Job::CloudSync`）与回传消息（`Msg::CloudSync`）的载荷枚举。
//!
//! 独立成文件避免膨胀 `bg/protocol.rs` 与 `bg/protocol_msgs.rs`；wasm 构建不编入。

use std::path::PathBuf;

use fullfold_core::sync::{
    ConflictChoice, ConflictDetail, ConflictResolution, HealthInfo, PairingCode, VersionEntry,
    VersionPreview,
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
    /// 部署向导启动自部署部署（部署令牌仅内存传递，绝不落盘/记录；M4b2b 接真实部署）。
    CloudSyncDeploy {
        /// 图库目标（代次隔离）。
        target: CloudLibraryTarget,
        /// Cloudflare API 令牌（仅内存传递，绝不落盘/记录）。
        token: String,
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
            | Self::CloudSyncDeploy { target, .. } => target,
        }
    }
}

/// 云同步后台回传消息集合。
pub enum CloudSyncMsg {
    /// 状态快照更新。
    CloudSyncSnapshot(CloudSyncUpdate),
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
    /// 部署向导启动结果（M4b2b 接入真实部署前返回明确占位错误）。
    CloudSyncDeploy {
        /// 库代次。
        library_gen: u64,
        /// 部署启动结果或人话错误（绝不回显令牌）。
        result: Result<(), String>,
    },
}
