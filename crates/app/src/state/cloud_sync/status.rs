//! 云同步状态推导、失败分类、退避与侧栏状态点纯函数（不触碰网络/磁盘）。

use fullfold_core::sync::{
    BackoffPolicy, ConflictRecordDraft, LibrarySyncState, RemoteError, RemoteErrorKind,
    SyncStartState, SyncScope,
    SkippedOversize, SyncBackend, SyncError, SyncLogEntry,
};

use super::config::CloudConnectionConfig;

/// 本地改动触发同步的防抖毫秒数。
pub const LOCAL_CHANGE_DEBOUNCE_MS: u64 = 1_500;
/// 前台轻量检查间隔范围（毫秒）。
pub const FOREGROUND_TICK_MIN_MS: u64 = 60_000;
/// 前台轻量检查间隔上限（毫秒）。
pub const FOREGROUND_TICK_MAX_MS: u64 = 120_000;
/// 后台轻量检查间隔范围（毫秒）。
pub const BACKGROUND_TICK_MIN_MS: u64 = 300_000;
/// 后台轻量检查间隔上限（毫秒）。
pub const BACKGROUND_TICK_MAX_MS: u64 = 420_000;
/// 回前台触发同步的最小间隔（防止频繁切窗刷请求）。
pub const FOREGROUND_TRIGGER_MIN_GAP_MS: i64 = 30_000;

// 失败/退避在核心 `LibrarySyncState.extra` 中的持久化键（核心原样保留未知字段）。
const EXTRA_FAILURE_KIND: &str = "app_cloud_failure_kind";
const EXTRA_FAILURE_MESSAGE: &str = "app_cloud_failure_message";
const EXTRA_BACKOFF_UNTIL_MS: &str = "app_cloud_backoff_until_ms";
const EXTRA_BACKOFF_ATTEMPTS: &str = "app_cloud_backoff_attempts";

/// 当前 Unix 毫秒时间戳。
pub fn cloud_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 云同步界面侧需要的库目标（随每次后台任务携带，保证代次隔离）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudLibraryTarget {
    /// 界面云同步代次（每次打开/切换图库递增）。
    pub library_gen: u64,
    /// 图库根目录。
    pub root: std::path::PathBuf,
    /// 图库 ID。
    pub library_id: String,
}

/// 失败分类（决定状态与是否自动退避重试）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudFailureKind {
    /// 密钥/密码失效或无权访问：进入「需要重新连接」，不再自动重试。
    Auth,
    /// 云端空间已满：阻塞状态，不自动重试。
    Quota,
    /// 网络/限流/5xx 等瞬时错误：静默退避自动重试。
    Transient,
    /// 其它配置或数据错误：展示人话，不自动重试。
    Other,
    /// 本机取消（切库/退出/断开）：不是失败，不写状态、不阻塞自动调度。
    Cancelled,
}

impl CloudFailureKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Auth => "auth",
            Self::Quota => "quota",
            Self::Transient => "transient",
            Self::Other => "other",
            Self::Cancelled => "cancelled",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "auth" => Some(Self::Auth),
            "quota" => Some(Self::Quota),
            "transient" => Some(Self::Transient),
            "other" => Some(Self::Other),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

/// 一次失败的面向用户描述（不含密钥/令牌）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudFailure {
    /// 失败分类。
    pub kind: CloudFailureKind,
    /// 中文人话文案。
    pub message: String,
    /// 是否值得自动退避重试。
    pub retryable: bool,
}

impl CloudFailure {
    /// 构造非重试类失败。
    pub fn other(message: impl Into<String>) -> Self {
        Self {
            kind: CloudFailureKind::Other,
            message: message.into(),
            retryable: false,
        }
    }

    /// 构造需要重新连接类失败。
    pub fn auth(message: impl Into<String>) -> Self {
        Self {
            kind: CloudFailureKind::Auth,
            message: message.into(),
            retryable: false,
        }
    }
}

/// 云同步状态的界面展示枚举（覆盖原型全部阻塞与运行态）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloudSyncStatus {
    /// 未连接或自动同步关闭。
    Disabled,
    /// 用户暂停了同步。
    Paused,
    /// 已同步。
    Synced,
    /// 正在同步。
    Syncing,
    /// 有本地待同步改动，或网络原因暂未同步。
    OfflineStaged,
    /// 云端存储空间已满。
    QuotaFull,
    /// 有需要用户确认的离线冲突。
    Conflict,
    /// 密钥/密码失效，需要重新连接。
    AuthExpired,
    /// 其它错误（中文人话）。
    Error(String),
    /// 有文件超过 1 GiB 未上传（其余内容已同步，非全部成功）。
    PartialUpload,
}

/// 状态推导输入（纯函数，便于单测覆盖全部状态）。
#[derive(Clone, Copy, Debug)]
pub struct CloudStatusInput<'a> {
    /// 是否已保存连接。
    pub connected: bool,
    /// 是否启用同步。
    pub enabled: bool,
    /// 是否暂停。
    pub paused: bool,
    /// 是否有同步请求在飞。
    pub syncing: bool,
    /// 待处理冲突数。
    pub open_conflicts: usize,
    /// 是否存在尚未推送的本地改动。
    pub pending_local_change: bool,
    /// 最近一次同步因超限跳过的文件数。
    pub skipped_oversize: usize,
    /// 最近一次失败（成功时清空）。
    pub last_failure: Option<&'a CloudFailure>,
}

/// 由状态输入推导展示状态（优先级：连接/暂停/开关 > 同步中 > 阻塞失败 > 冲突 > 瞬时失败 > 待推改动 > 已同步）。
pub fn derive_status(input: &CloudStatusInput<'_>) -> CloudSyncStatus {
    if !input.connected {
        return CloudSyncStatus::Disabled;
    }
    if input.paused {
        return CloudSyncStatus::Paused;
    }
    if !input.enabled {
        return CloudSyncStatus::Disabled;
    }
    if input.syncing {
        return CloudSyncStatus::Syncing;
    }
    if let Some(failure) = input.last_failure {
        match failure.kind {
            CloudFailureKind::Auth => return CloudSyncStatus::AuthExpired,
            CloudFailureKind::Quota => return CloudSyncStatus::QuotaFull,
            CloudFailureKind::Other => return CloudSyncStatus::Error(failure.message.clone()),
            CloudFailureKind::Cancelled | CloudFailureKind::Transient => {}
        }
    }
    if input.open_conflicts > 0 {
        return CloudSyncStatus::Conflict;
    }
    if input.skipped_oversize > 0 {
        return CloudSyncStatus::PartialUpload;
    }
    if input.pending_local_change {
        return CloudSyncStatus::OfflineStaged;
    }
    if input
        .last_failure
        .is_some_and(|failure| failure.kind == CloudFailureKind::Transient)
    {
        return CloudSyncStatus::OfflineStaged;
    }
    CloudSyncStatus::Synced
}

/// 把核心/远端错误归类为人话失败；不包含任何密钥。
pub fn classify_sync_error(backend: SyncBackend, error: &SyncError) -> CloudFailure {
    match error {
        SyncError::Remote(remote) => classify_remote_error(backend, remote),
        SyncError::Conflict(_) => CloudFailure {
            kind: CloudFailureKind::Transient,
            message: error.human_message(),
            retryable: true,
        },
        SyncError::Io(_) | SyncError::Json(_) | SyncError::Core(_) => CloudFailure {
            kind: CloudFailureKind::Other,
            message: error.human_message(),
            retryable: false,
        },
        SyncError::Locked(_) => CloudFailure {
            kind: CloudFailureKind::Transient,
            message: error.human_message(),
            retryable: true,
        },
        SyncError::Protocol(_) | SyncError::Invalid(_) | SyncError::TooLarge { .. } => CloudFailure {
            kind: CloudFailureKind::Other,
            message: error.human_message(),
            retryable: false,
        },
        SyncError::Paused => CloudFailure {
            kind: CloudFailureKind::Cancelled,
            message: error.human_message(),
            retryable: false,
        },
    }
}

/// 把远端错误归类为人话失败；`Auth`/`Permission` → 重新连接，配额 → 空间已满，
/// 网络/限流/5xx → 瞬时退避，其它 → 普通错误。
pub fn classify_remote_error(backend: SyncBackend, error: &RemoteError) -> CloudFailure {
    let message = error.human_message_for(backend);
    match &error.kind {
        RemoteErrorKind::Auth | RemoteErrorKind::Permission => CloudFailure {
            kind: CloudFailureKind::Auth,
            message,
            retryable: false,
        },
        RemoteErrorKind::QuotaExceeded => CloudFailure {
            kind: CloudFailureKind::Quota,
            message,
            retryable: false,
        },
        RemoteErrorKind::Network | RemoteErrorKind::RateLimited { .. } => CloudFailure {
            kind: CloudFailureKind::Transient,
            message,
            retryable: true,
        },
        RemoteErrorKind::Server { status } if (500..=599).contains(status) => CloudFailure {
            kind: CloudFailureKind::Transient,
            message,
            retryable: true,
        },
        RemoteErrorKind::Conflict { .. } => CloudFailure {
            kind: CloudFailureKind::Transient,
            message,
            retryable: true,
        },
        RemoteErrorKind::Cancelled => CloudFailure {
            kind: CloudFailureKind::Cancelled,
            message,
            retryable: false,
        },
        _ => CloudFailure {
            kind: CloudFailureKind::Other,
            message,
            retryable: false,
        },
    }
}

/// 本机取消的通用人话文案；取消结果按此识别并整体丢弃。
pub const CANCELLED_MESSAGE: &str = "同步已取消。";

/// 远端错误是否只是本机取消。
pub fn is_cancelled_remote_error(error: &RemoteError) -> bool {
    matches!(error.kind, RemoteErrorKind::Cancelled)
}

/// 同步错误是否只是本机取消（不是失败，不写错误/退避）。
pub fn is_cancelled_sync_error(error: &SyncError) -> bool {
    matches!(error, SyncError::Remote(remote) if is_cancelled_remote_error(remote))
}

/// 失败对象是否只是本机取消。
pub fn is_cancelled_failure(failure: &CloudFailure) -> bool {
    failure.kind == CloudFailureKind::Cancelled
}

/// 同步重试退避策略（与核心默认一致：2s 起，2 倍增长，封顶 5 分钟，±20% 抖动）。
pub fn backoff_policy() -> BackoffPolicy {
    BackoffPolicy::default()
}

/// 退避抖动种子：由库 ID 与前序失败次数确定，保证同输入可复现。
pub fn backoff_seed(library_id: &str, attempt: u32) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in library_id.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^ (attempt as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// 计算下一次退避截止时间（Unix 毫秒）与累计次数；`attempt` 从 0 开始。
pub fn next_backoff_until(
    now_ms: i64,
    attempt: u32,
    error: Option<&SyncError>,
    seed: u64,
) -> (i64, u32) {
    let delay = backoff_policy().next_delay(attempt, error, seed);
    (
        now_ms.saturating_add(delay.as_millis() as i64),
        attempt.saturating_add(1),
    )
}

/// 从核心同步状态读取持久化的失败分类与退避信息。
pub fn read_persisted_failure(
    state: &LibrarySyncState,
) -> (Option<CloudFailure>, Option<i64>, u32) {
    let kind = state
        .extra
        .get(EXTRA_FAILURE_KIND)
        .and_then(|v| v.as_str())
        .and_then(CloudFailureKind::parse);
    let failure = match kind {
        Some(kind) => {
            let message = state
                .extra
                .get(EXTRA_FAILURE_MESSAGE)
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .or_else(|| state.last_error.clone())
                .unwrap_or_else(|| "同步失败，请稍后重试。".to_string());
            Some(CloudFailure {
                kind,
                message,
                retryable: kind == CloudFailureKind::Transient,
            })
        }
        None => state.last_error.as_ref().map(|message| CloudFailure {
            kind: CloudFailureKind::Other,
            message: message.clone(),
            retryable: false,
        }),
    };
    let backoff_until_ms = state
        .extra
        .get(EXTRA_BACKOFF_UNTIL_MS)
        .and_then(|v| v.as_i64());
    let attempts = state
        .extra
        .get(EXTRA_BACKOFF_ATTEMPTS)
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
        .min(u32::MAX as u64) as u32;
    match failure {
        Some(failure) => (Some(failure), backoff_until_ms, attempts),
        None => (None, None, 0),
    }
}

/// 把失败分类与退避信息写入核心同步状态的 `extra`（未知字段由核心原样保留）。
/// `failure = None` 时清空全部失败/退避记录。
pub fn write_persisted_failure(
    state: &mut LibrarySyncState,
    failure: Option<&CloudFailure>,
    backoff_until_ms: Option<i64>,
    attempts: u32,
) {
    match failure {
        Some(failure) => {
            state
                .extra
                .insert(EXTRA_FAILURE_KIND.into(), failure.kind.as_str().into());
            state
                .extra
                .insert(EXTRA_FAILURE_MESSAGE.into(), failure.message.clone().into());
            match backoff_until_ms {
                Some(until) => {
                    state
                        .extra
                        .insert(EXTRA_BACKOFF_UNTIL_MS.into(), until.into());
                }
                None => {
                    state.extra.remove(EXTRA_BACKOFF_UNTIL_MS);
                }
            }
            state
                .extra
                .insert(EXTRA_BACKOFF_ATTEMPTS.into(), (attempts as u64).into());
        }
        None => {
            state.extra.remove(EXTRA_FAILURE_KIND);
            state.extra.remove(EXTRA_FAILURE_MESSAGE);
            state.extra.remove(EXTRA_BACKOFF_UNTIL_MS);
            state.extra.remove(EXTRA_BACKOFF_ATTEMPTS);
        }
    }
}

/// 一次同步的结果摘要（供界面更新日志/提示）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudSyncOutcomeKind {
    /// 已是最新。
    UpToDate,
    /// 已上传本地改动。
    Uploaded,
    /// 已下载远端更新。
    Downloaded,
    /// 已合并双方改动。
    Merged,
    /// 已恢复历史版本。
    Restored,
    /// 同步关闭（零网络请求）。
    Disabled,
    /// 同步暂停（零网络请求）。
    Paused,
    /// 新连接尚未选择范围并开始（零上传）。
    ScopeNotStarted,
}

/// 一次同步的摘要信息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudSyncOutcomeSummary {
    /// 结果分类。
    pub kind: CloudSyncOutcomeKind,
    /// 面向用户的一句话摘要。
    pub summary: String,
    /// 同步后提交序号。
    pub seq: Option<u64>,
    /// 本次新发现的冲突数。
    pub conflicts: usize,
}

/// 后台云同步任务回调来源。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudSyncTrigger {
    /// 刷新本地连接/状态/日志/冲突（不联网）。
    Refresh,
    /// 手动立即同步。
    ManualSync,
    /// 定时/防抖自动同步。
    AutoSync,
    /// 保存连接后触发同步。
    SaveConnection,
    /// 修改同步开关/暂停/视频开关。
    SetOptions,
    /// 断开连接。
    Disconnect,
    /// 仅刷新冲突列表。
    Conflicts,
    /// 解决冲突后触发同步收敛。
    ResolveConflict,
    /// 撤销冲突解决后刷新。
    UndoResolution,
    /// 恢复历史版本。
    RestoreVersion,
}

/// 后台一次操作后回传给界面的完整快照。
#[derive(Clone, Debug)]
pub struct CloudSyncSnapshot {
    /// 所属界面云同步代次。
    pub library_gen: u64,
    /// 图库 ID。
    pub library_id: String,
    /// 当前连接配置（未连接为 `None`）。
    pub connection: Option<CloudConnectionConfig>,
    /// 当前自部署连接密钥的脱敏尾号摘要（其它后端或未连接为 `None`）。
    pub key_hint: Option<String>,
    /// 核心状态中的同步开关。
    pub enabled: bool,
    /// 核心状态中的暂停开关。
    pub paused: bool,
    /// 是否同步视频原文件（等价 `sync_scope.videos`，兼容现有界面）。
    pub sync_videos: bool,
    /// 分类同步范围选择。
    pub sync_scope: SyncScope,
    /// 显式开始状态门。
    pub sync_start: SyncStartState,
    /// 最近一次成功同步时间（Unix 毫秒）。
    pub last_sync_ms: Option<i64>,
    /// 最近一次同步摘要。
    pub last_sync_summary: Option<String>,
    /// 核心状态最近错误原文。
    pub last_error: Option<String>,
    /// 最近同步日志（按时间正序，最新在末尾）。
    pub recent_log: Vec<SyncLogEntry>,
    /// 待处理冲突草稿。
    pub open_conflicts: Vec<ConflictRecordDraft>,
    /// 同步执行中标记。
    pub syncing: bool,
    /// 最近一次失败分类（成功为空）。
    pub last_failure: Option<CloudFailure>,
    /// 退避截止时间（Unix 毫秒）。
    pub backoff_until_ms: Option<i64>,
    /// 连续失败/退避次数。
    pub backoff_attempts: u32,
    /// 最近一次同步因超限跳过的文件列表（本地原件保留）。
    pub skipped_oversize: Vec<SkippedOversize>,
}

/// 后台操作结果：快照 + 可选同步结果摘要 + 触发来源。
#[derive(Clone, Debug)]
pub struct CloudSyncUpdate {
    /// 最新状态快照。
    pub snapshot: CloudSyncSnapshot,
    /// 本次同步摘要（未发生同步时为 `None`）。
    pub outcome: Option<CloudSyncOutcomeSummary>,
    /// 操作来源。
    pub trigger: CloudSyncTrigger,
}

/// 连接测试反馈（成功/失败人话）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestFeedback {
    /// 是否成功。
    pub ok: bool,
    /// 人话文案。
    pub message: String,
}

/// 前台切回时的动作建议。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudForegroundAction {
    /// 正常触发一次轻量同步。
    SyncNow,
    /// 上次是网络类失败：清退避并立即补同步。
    RetryNow,
}

/// 侧栏状态点色调（纯数据，M3b 渲染用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudStatusTone {
    /// 中性（未启用/暂停）。
    Neutral,
    /// 正常（已同步）。
    Ok,
    /// 进行中（同步中）。
    Busy,
    /// 需注意（待同步/冲突）。
    Warning,
    /// 错误/阻塞（空间已满、凭证失效、其它错误）。
    Danger,
}

/// 侧栏状态点数据。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloudSidebarIndicator {
    /// 圆点色调。
    pub tone: CloudStatusTone,
    /// 简短状态文案。
    pub label: &'static str,
    /// 是否需要用户处理（冲突/凭证/空间/错误）。
    pub needs_attention: bool,
}

/// 生成侧栏状态点数据（纯函数，M3b 直接消费）。
pub fn sidebar_indicator(status: &CloudSyncStatus) -> CloudSidebarIndicator {
    match status {
        CloudSyncStatus::Disabled => CloudSidebarIndicator {
            tone: CloudStatusTone::Neutral,
            label: "云同步未开启",
            needs_attention: false,
        },
        CloudSyncStatus::Paused => CloudSidebarIndicator {
            tone: CloudStatusTone::Neutral,
            label: "同步已暂停",
            needs_attention: false,
        },
        CloudSyncStatus::Synced => CloudSidebarIndicator {
            tone: CloudStatusTone::Ok,
            label: "已同步",
            needs_attention: false,
        },
        CloudSyncStatus::Syncing => CloudSidebarIndicator {
            tone: CloudStatusTone::Busy,
            label: "正在同步",
            needs_attention: false,
        },
        CloudSyncStatus::OfflineStaged => CloudSidebarIndicator {
            tone: CloudStatusTone::Warning,
            label: "有改动待同步",
            needs_attention: false,
        },
        CloudSyncStatus::Conflict => CloudSidebarIndicator {
            tone: CloudStatusTone::Warning,
            label: "有冲突待处理",
            needs_attention: true,
        },
        CloudSyncStatus::QuotaFull => CloudSidebarIndicator {
            tone: CloudStatusTone::Danger,
            label: "云端空间已满",
            needs_attention: true,
        },
        CloudSyncStatus::AuthExpired => CloudSidebarIndicator {
            tone: CloudStatusTone::Danger,
            label: "需要重新连接",
            needs_attention: true,
        },
        CloudSyncStatus::Error(_) => CloudSidebarIndicator {
            tone: CloudStatusTone::Danger,
            label: "同步出错",
            needs_attention: true,
        },
        CloudSyncStatus::PartialUpload => CloudSidebarIndicator {
            tone: CloudStatusTone::Warning,
            label: "部分文件未上传",
            needs_attention: true,
        },
    }
}

/// 凭据失效时的状态文案：按后端区分密钥/应用密码。
pub fn auth_expired_message(kind: Option<super::config::CloudBackendKind>) -> &'static str {
    match kind {
        Some(super::config::CloudBackendKind::WebDav) => "应用密码失效，请重新连接",
        _ => "密钥失效，请重新连接",
    }
}

/// 运行态「我的图库」状态行文案（与原型逐条一致）。
pub fn daily_status_line(
    status: &CloudSyncStatus,
    enabled: bool,
    paused: bool,
    kind: Option<super::config::CloudBackendKind>,
) -> String {
    if !enabled {
        return "自动同步已关闭".to_string();
    }
    if paused {
        return "已暂停同步".to_string();
    }
    match status {
        CloudSyncStatus::Disabled => "云同步未开启".to_string(),
        CloudSyncStatus::Paused => "已暂停同步".to_string(),
        CloudSyncStatus::Synced => "刚刚已同步 · 新改动会自动同步".to_string(),
        CloudSyncStatus::Syncing => "正在同步，首次上传可能需要一些时间…".to_string(),
        CloudSyncStatus::OfflineStaged => "改动已保存在本机，联网后自动同步".to_string(),
        CloudSyncStatus::QuotaFull => "空间已满，腾出空间后再试".to_string(),
        CloudSyncStatus::Conflict => "两台电脑修改了同一处批注".to_string(),
        CloudSyncStatus::AuthExpired => auth_expired_message(kind).to_string(),
        CloudSyncStatus::Error(message) => message.clone(),
        CloudSyncStatus::PartialUpload => "部分文件未上传".to_string(),
    }
}

/// 运行态「同步视频」说明文案（开关两态）。
pub fn sync_videos_note(on: bool) -> &'static str {
    if on {
        "视频原文件也会同步上传，占用存储空间和流量。"
    } else {
        "只同步封面、标题和元数据。另一台电脑会显示封面，可随时按需下载视频。"
    }
}

/// 运行态主操作（随状态切换）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudDailyPrimaryAction {
    /// 立即同步；`enabled` 为 false 时（同步中）禁用。
    SyncNow {
        /// 是否可点。
        enabled: bool,
    },
    /// 空间已满时重新检查。
    RecheckQuota,
    /// 凭据失效时更新凭据。
    RepairCredentials,
    /// 离线冲突时查看冲突。
    ViewConflict,
}

/// 运行态可用操作集合。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloudDailyActions {
    /// 状态对应的主操作（关闭/暂停时为空）。
    pub primary: Option<CloudDailyPrimaryAction>,
    /// 暂停/继续按钮文案；关闭时为空。
    pub toggle_pause_label: Option<&'static str>,
}

/// 运行态操作映射：关闭无操作；暂停只显示继续同步；其余按状态给主操作 + 暂停同步。
pub fn daily_actions(
    status: &CloudSyncStatus,
    enabled: bool,
    paused: bool,
) -> CloudDailyActions {
    if !enabled {
        return CloudDailyActions {
            primary: None,
            toggle_pause_label: None,
        };
    }
    if paused {
        return CloudDailyActions {
            primary: None,
            toggle_pause_label: Some("继续同步"),
        };
    }
    let primary = match status {
        CloudSyncStatus::QuotaFull => CloudDailyPrimaryAction::RecheckQuota,
        CloudSyncStatus::Conflict => CloudDailyPrimaryAction::ViewConflict,
        CloudSyncStatus::AuthExpired => CloudDailyPrimaryAction::RepairCredentials,
        CloudSyncStatus::Syncing => CloudDailyPrimaryAction::SyncNow { enabled: false },
        _ => CloudDailyPrimaryAction::SyncNow { enabled: true },
    };
    CloudDailyActions {
        primary: Some(primary),
        toggle_pause_label: Some("暂停同步"),
    }
}

/// 侧栏云同步图标悬停提示（正常态仅悬停显示「已同步 · 刚刚」）。
pub fn sidebar_tooltip(status: &CloudSyncStatus) -> &'static str {
    match status {
        CloudSyncStatus::Disabled => "云同步未开启",
        CloudSyncStatus::Paused => "同步已暂停",
        CloudSyncStatus::Synced => "已同步 · 刚刚",
        CloudSyncStatus::Syncing => "正在同步",
        CloudSyncStatus::OfflineStaged => "有改动待同步",
        CloudSyncStatus::QuotaFull => "云端空间已满",
        CloudSyncStatus::Conflict => "有冲突待处理",
        CloudSyncStatus::AuthExpired => "需要重新连接",
        CloudSyncStatus::Error(_) => "同步出错",
        CloudSyncStatus::PartialUpload => "部分文件未上传",
    }
}

/// 确定性区间取值（供定时错峰与测试）。
pub fn deterministic_offset(seed: u64, min_ms: u64, max_ms: u64) -> u64 {
    if max_ms <= min_ms {
        return min_ms;
    }
    let span = max_ms - min_ms + 1;
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    min_ms + (z % span)
}

pub(super) fn tick_seed(library_id: &str, generation: u64) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in library_id.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^ generation.wrapping_mul(0x9E37_79B9_7F4A_7C15)
}
