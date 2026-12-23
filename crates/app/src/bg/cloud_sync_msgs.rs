//! 云同步后台任务（`Job::CloudSync`）与回传消息（`Msg::CloudSync`）的载荷枚举。
//!
//! 独立成文件避免膨胀 `bg/protocol.rs` 与 `bg/protocol_msgs.rs`；wasm 构建不编入。

use std::path::PathBuf;

use fullfold_core::sync::{ConflictChoice, ConflictDetail, ConflictResolution, VersionEntry};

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
            | Self::CloudSyncRestoreVersion { target, .. }
            | Self::CloudSyncDownloadVideo { target, .. } => target,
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
}
