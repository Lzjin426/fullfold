//! 云同步后台执行器（纯执行逻辑，不依赖 GPUI；桌面端由 `bg::CloudRuntime` 串行调用）。
//!
//! 所有状态/连接/密钥/冲突/日志位于库外 `<config_dir>/sync/`；本地图库读写始终独立可用。
//! 联网只发生在显式同步/测试/历史/按需视频下载；暂停/关闭路径在构造远端前即返回，
//! 保证零网络请求。测试可注入 [`RemoteFactory`] 与 [`SecretStore`] 替换真实远端。

#![cfg(not(target_family = "wasm"))]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fullfold_core::config::edition::Edition;
use fullfold_core::sync::{
    LibrarySyncState, RemoteError, RemoteErrorKind, SyncBackend, SyncCapacity, SyncEngine,
    SyncError, SyncOutcomeStatus, SyncPaths, SyncProgress, SyncRemote, SyncScope, SyncStartState,
};

use crate::platform::secrets::{CloudSecretStore, SecretStore};
pub use crate::state::cloud_sync::*;
use super::cloud_sync_progress::EngineControl;
pub use super::cloud_sync_runtime::{
    CloudContextFactory, CloudMsgSink, CloudScheduler, CLOUD_SHUTDOWN_WAIT,
};
pub(super) use super::cloud_sync_runtime::{no_network_outcome, outcome_summary};
pub use super::cloud_sync_more::{refresh, refresh_with_trigger};
pub(super) use super::cloud_sync_more::{
    clear_failure_record, record_failure_record, save_bundle_state, update_from_bundle,
};

/// 远端构造器：生产环境按配置构造真实 S3/WebDAV；测试注入内存假远端。
pub type RemoteFactory = Arc<
    dyn Fn(&CloudConnectionConfig, &CloudSecret) -> Result<Box<dyn SyncRemote>, RemoteError>
        + Send
        + Sync,
>;

/// 单次云同步任务所需的全部上下文（不含任何明文密钥落盘）。
#[derive(Clone)]
pub struct CloudSyncContext {
    /// 图库根目录。
    pub root: PathBuf,
    /// 应用配置目录（库外同步状态根）。
    pub config_dir: PathBuf,
    /// 图库 ID。
    pub library_id: String,
    /// 界面云同步代次（随快照回传，界面据此丢弃旧库结果）。
    pub library_gen: u64,
    /// 当前运行身份（决定凭据账户名）。
    pub edition: Edition,
    /// 设备可读名称（首次创建设备身份时写入）。
    pub device_name: String,
    /// 凭据存储。
    pub store: Arc<dyn SecretStore>,
    /// 远端构造器。
    pub remote_factory: RemoteFactory,
    /// 本次运行取消标记（切库/断开/退出时置位；包装远端在每次操作前后检查）。
    pub cancel: Arc<AtomicBool>,
    /// 独立暂停标记（在对象/分块安全边界停下并保留进度；与取消互不影响）。
    pub pause: Arc<AtomicBool>,
    /// 进度回调（由后台运行器注入并节流；直接调用引擎时可为空）。
    pub progress: Option<Arc<dyn Fn(SyncProgress) + Send + Sync>>,
}

impl CloudSyncContext {
    /// 测试/嵌入用构造。
    pub fn new(
        root: PathBuf,
        config_dir: PathBuf,
        library_id: String,
        library_gen: u64,
        edition: Edition,
        device_name: impl Into<String>,
        store: Arc<dyn SecretStore>,
        remote_factory: RemoteFactory,
    ) -> Self {
        Self {
            root,
            config_dir,
            library_id,
            library_gen,
            edition,
            device_name: device_name.into(),
            store,
            remote_factory,
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            progress: None,
        }
    }

    /// 绑定外部取消标记（后台运行器同一库代次共享一个标记）。
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = cancel;
        self
    }

    /// 绑定独立暂停标记。
    pub fn with_pause(mut self, pause: Arc<AtomicBool>) -> Self {
        self.pause = pause;
        self
    }

    /// 绑定真实进度回调。
    pub fn with_progress(
        mut self,
        progress: Arc<dyn Fn(SyncProgress) + Send + Sync>,
    ) -> Self {
        self.progress = Some(progress);
        self
    }

    /// 当前取消标记是否已置位。
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// 当前暂停标记是否已置位。
    pub fn is_paused(&self) -> bool {
        self.pause.load(Ordering::SeqCst)
    }

    /// 生产构造：从当前身份解析配置目录、系统凭据存储与真实远端构造器。
    pub fn production(target: CloudLibraryTarget) -> Result<Self, String> {
        let edition = crate::edition::current();
        let config_dir = fullfold_core::config::paths::config_dir_for(edition)
            .ok_or_else(|| "无法定位应用配置目录".to_string())?;
        Ok(Self {
            root: target.root,
            config_dir,
            library_id: target.library_id,
            library_gen: target.library_gen,
            edition,
            device_name: default_device_name(edition),
            store: Arc::new(CloudSecretStore::new()),
            remote_factory: default_remote_factory(),
            cancel: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            progress: None,
        })
    }

    pub(super) fn paths(&self) -> SyncPaths {
        SyncPaths::for_library(&self.config_dir, &self.library_id)
    }
}

/// 首次创建设备身份时的可读名称（不含用户名/主机名等个人信息）。
pub fn default_device_name(edition: Edition) -> String {
    let platform = if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "linux") {
        "Linux"
    } else {
        "Desktop"
    };
    format!("{} ({platform})", edition.app_name())
}

pub use super::cloud_sync_remote_build::{build_remote, default_remote_factory};

pub(super) fn describe_sync_error(backend: SyncBackend, error: &SyncError) -> String {
    match error {
        SyncError::Remote(remote) => remote.human_message_for(backend),
        other => other.to_string(),
    }
}

pub(super) fn load_secret_for(
    ctx: &CloudSyncContext,
    connection: &CloudConnectionConfig,
) -> Result<CloudSecret, CloudFailure> {
    let account = secret_account_for(ctx.edition, &ctx.library_id, connection);
    let raw = match ctx.store.load(&account) {
        Ok(Some(raw)) => raw,
        Ok(None) => {
            return Err(CloudFailure::auth(
                "云同步凭据已丢失，请重新填写连接信息。",
            ))
        }
        Err(_) => {
            return Err(CloudFailure::auth(
                "无法读取云同步凭据，请重新填写连接信息。",
            ))
        }
    };
    let secret = CloudSecret::from_store_str(&raw).map_err(|message| CloudFailure::auth(message))?;
    secret
        .validate_for(connection.kind())
        .map_err(|message| CloudFailure::auth(message))?;
    Ok(secret)
}

pub(super) fn build_remote_checked(
    ctx: &CloudSyncContext,
    connection: &CloudConnectionConfig,
    secret: &CloudSecret,
) -> Result<Box<dyn SyncRemote>, CloudFailure> {
    if ctx.is_cancelled() {
        return Err(CloudFailure {
            kind: CloudFailureKind::Cancelled,
            message: CANCELLED_MESSAGE.to_string(),
            retryable: false,
        });
    }
    connection
        .validate()
        .map_err(|message| CloudFailure {
            kind: CloudFailureKind::Other,
            message,
            retryable: false,
        })?;
    let backend = connection.kind().sync_backend();
    let inner = match (ctx.remote_factory)(connection, secret) {
        Ok(inner) => inner,
        Err(error) => {
            if ctx.is_cancelled() || is_cancelled_remote_error(&error) {
                return Err(CloudFailure {
                    kind: CloudFailureKind::Cancelled,
                    message: CANCELLED_MESSAGE.to_string(),
                    retryable: false,
                });
            }
            return Err(classify_remote_error(backend, &error));
        }
    };
    Ok(super::cloud_sync_runtime::wrap_cancellable(
        inner,
        ctx.cancel.clone(),
        ctx.pause.clone(),
    ))
}

pub(super) fn open_engine(ctx: &CloudSyncContext) -> Result<SyncEngine, SyncError> {
    SyncEngine::open(&ctx.root, &ctx.config_dir, &ctx.device_name)
}

/// 连接测试：构造远端并调用 `test_connection`，返回人话成功/失败（绝不回显密钥）。
pub fn test_connection(
    ctx: &CloudSyncContext,
    config: &CloudConnectionConfig,
    secret: &CloudSecret,
) -> Result<String, String> {
    if ctx.is_cancelled() {
        return Err(CANCELLED_MESSAGE.to_string());
    }
    config.validate()?;
    secret.validate_for(config.kind())?;
    let remote = build_remote_checked(ctx, config, secret)
        .map_err(|failure| failure.message)?;
    let backend = config.kind().sync_backend();
    if let Err(error) = remote.test_connection() {
        if ctx.is_cancelled() || is_cancelled_remote_error(&error) {
            return Err(CANCELLED_MESSAGE.to_string());
        }
        return Err(error.human_message_for(backend));
    }
    Ok("连接成功，可以开始同步了。".to_string())
}

/// 只保存连接（非密配置 + 系统凭据存储 + 状态落盘），**不发任何网络请求**。
///
/// 写入顺序保证旧连接不丢：先写新凭据 → 删除旧连接凭据（失败则回滚新凭据并保留旧连接）
/// → 最后原子写 `connection.json`（失败则清理新凭据并尽量恢复旧凭据）。
pub fn save_connection_only(
    ctx: &CloudSyncContext,
    config: &CloudConnectionConfig,
    secret: &CloudSecret,
    sync_videos: bool,
) -> Result<CloudSyncUpdate, String> {
    let normalized = persist_connection(ctx, config, secret, sync_videos)?;
    Ok(update_from_bundle(
        ctx,
        Some(normalized),
        CloudSyncTrigger::SaveConnection,
        None,
    ))
}

fn persist_connection(
    ctx: &CloudSyncContext,
    config: &CloudConnectionConfig,
    secret: &CloudSecret,
    _sync_videos: bool,
) -> Result<CloudConnectionConfig, String> {
    let normalized = (*config).clone().normalized();
    let config = &normalized;
    config.validate()?;
    secret.validate_for(config.kind())?;
    let new_account = secret_account_for(ctx.edition, &ctx.library_id, config);
    let encoded = secret.to_store_string()?;
    let old_connection = load_connection(&ctx.config_dir, &ctx.library_id);
    let old_account = old_connection
        .as_ref()
        .map(|old| secret_account_for(ctx.edition, &ctx.library_id, old));
    let same_account = old_account.as_deref() == Some(new_account.as_str());
    let old_raw = old_account
        .as_ref()
        .and_then(|account| ctx.store.load(account).ok().flatten());
    if let Err(error) = ctx.store.save(&new_account, &encoded) {
        return Err(format!("保存云同步凭据失败：{error}"));
    }
    let mut old_secret_removed = false;
    if let Some(old_account) = old_account.as_deref() {
        if !same_account {
            if let Err(error) = ctx.store.delete(old_account) {
                let _ = ctx.store.delete(&new_account);
                return Err(format!(
                    "删除旧连接凭据失败：{error}（已保留原连接，请重试）"
                ));
            }
            old_secret_removed = true;
        }
    }
    if let Err(error) = save_connection(&ctx.config_dir, &ctx.library_id, config) {
        let _ = ctx.store.delete(&new_account);
        if same_account {
            if let Some(raw) = old_raw.as_deref() {
                let _ = ctx.store.save(&new_account, raw);
            }
        } else if old_secret_removed {
            if let (Some(old_account), Some(raw)) = (old_account.as_deref(), old_raw.as_deref()) {
                let _ = ctx.store.save(old_account, raw);
            }
        }
        return Err(format!("保存连接配置失败：{error}"));
    }
    let paths = ctx.paths();
    let mut state = paths
        .load_state()
        .unwrap_or_else(|_| LibrarySyncState::new(ctx.library_id.clone()));
    state.sync_enabled = true;
    state.paused = false;
    // 新连接保存后进入「待选范围」：默认图像/剪藏开、视频关，用户明确开始前零上传。
    state.sync_scope = SyncScope::default();
    state.sync_start = SyncStartState::NotStarted;
    state.last_error = None;
    state.skipped_oversize.clear();
    write_persisted_failure(&mut state, None, None, 0);
    save_bundle_state(ctx, &state);
    let _ = ctx.paths().clear_progress();
    // 新连接已生效且持久化 paused=false：同步清除本次运行的暂停令牌，
    // 避免暂停态下更换存储/部署完成后后续同步仍被零网络拦截。
    ctx.pause.store(false, Ordering::SeqCst);
    Ok(normalized)
}

/// 保存连接（非密配置 + 系统凭据存储 + 状态落盘）。
///
/// 所有保存连接入口（S3 / WebDAV / 部署完成 / 配对）统一走此事务：保存后处于
/// 「待选范围」状态（`sync_start = NotStarted`），**不发起任何上传**；只有用户
/// 明确 [`start_sync`] 之后才按所选范围同步。为兼容旧调用名保留 `_and_sync` 命名。
#[allow(clippy::too_many_arguments)]
pub fn save_connection_and_sync(
    ctx: &CloudSyncContext,
    config: &CloudConnectionConfig,
    secret: &CloudSecret,
    sync_videos: bool,
    _now_ms: i64,
) -> Result<CloudSyncUpdate, String> {
    let connection = persist_connection(ctx, config, secret, sync_videos)?;
    Ok(update_from_bundle(
        ctx,
        Some(connection),
        CloudSyncTrigger::SaveConnection,
        None,
    ))
}

fn sync_guard_update(
    ctx: &CloudSyncContext,
    connection: CloudConnectionConfig,
    trigger: CloudSyncTrigger,
    manual: bool,
    now_ms: i64,
) -> Result<LibrarySyncState, CloudSyncUpdate> {
    let state = ctx
        .paths()
        .load_state()
        .unwrap_or_else(|_| LibrarySyncState::new(ctx.library_id.clone()));
    if !state.sync_enabled {
        return Err(update_from_bundle(
            ctx,
            Some(connection),
            trigger,
            Some(no_network_outcome(CloudSyncOutcomeKind::Disabled, "同步已关闭")),
        ));
    }
    if state.paused || ctx.is_paused() {
        return Err(update_from_bundle(
            ctx,
            Some(connection),
            trigger,
            Some(no_network_outcome(CloudSyncOutcomeKind::Paused, "同步已暂停")),
        ));
    }
    if !state.sync_started() {
        return Err(update_from_bundle(
            ctx,
            Some(connection),
            trigger,
            Some(no_network_outcome(
                CloudSyncOutcomeKind::ScopeNotStarted,
                "尚未选择同步范围并开始同步，未上传任何内容。",
            )),
        ));
    }
    if !manual {
        let (_, backoff_until, _) = read_persisted_failure(&state);
        if backoff_until.is_some_and(|until| now_ms < until) {
            return Err(update_from_bundle(ctx, Some(connection), trigger, None));
        }
    }
    Ok(state)
}

fn prepare_remote(
    ctx: &CloudSyncContext,
    connection: &CloudConnectionConfig,
    trigger: CloudSyncTrigger,
    now_ms: i64,
) -> Result<(Box<dyn SyncRemote>, SyncEngine), CloudSyncUpdate> {
    if ctx.is_cancelled() {
        return Err(update_from_bundle(
            ctx,
            Some(connection.clone()),
            trigger,
            None,
        ));
    }
    let secret = match load_secret_for(ctx, connection) {
        Ok(secret) => secret,
        Err(failure) => {
            record_failure_record(ctx, &failure, None, 0);
            return Err(update_from_bundle(
                ctx,
                Some(connection.clone()),
                trigger,
                None,
            ));
        }
    };
    let remote = match build_remote_checked(ctx, connection, &secret) {
        Ok(remote) => remote,
        Err(failure) => {
            record_failure_record(ctx, &failure, None, 0);
            return Err(update_from_bundle(
                ctx,
                Some(connection.clone()),
                trigger,
                None,
            ));
        }
    };
    let engine = match open_engine(ctx) {
        Ok(engine) => engine,
        Err(error) => {
            if !ctx.is_cancelled() {
                let failure = CloudFailure::other(error.human_message());
                record_failure_record(ctx, &failure, None, 0);
            }
            return Err(update_from_bundle(
                ctx,
                Some(connection.clone()),
                trigger,
                None,
            ));
        }
    };
    let _ = now_ms;
    Ok((remote, engine))
}

fn run_sync_engine(
    ctx: &CloudSyncContext,
    connection: CloudConnectionConfig,
    manual: bool,
    trigger: CloudSyncTrigger,
    now_ms: i64,
    remote: &dyn SyncRemote,
    engine: &SyncEngine,
) -> CloudSyncUpdate {
    let previous_state = ctx
        .paths()
        .load_state()
        .unwrap_or_else(|_| LibrarySyncState::new(ctx.library_id.clone()));
    let backend = connection.kind().sync_backend();
    let control = EngineControl {
        pause: &ctx.pause,
        progress: ctx.progress.clone(),
    };
    match engine.sync_once_with(remote, now_ms, &control) {
        Ok(outcome) => {
            if ctx.is_cancelled() {
                return update_from_bundle(ctx, Some(connection), trigger, None);
            }
            if matches!(
                outcome.status,
                SyncOutcomeStatus::Disabled | SyncOutcomeStatus::Paused
            ) {
                return update_from_bundle(
                    ctx,
                    Some(connection),
                    trigger,
                    Some(outcome_summary(&outcome.status, &outcome)),
                );
            }
            clear_failure_record(ctx);
            let summary = outcome_summary(&outcome.status, &outcome);
            update_from_bundle(ctx, Some(connection), trigger, Some(summary))
        }
        Err(error) => {
            if is_cancelled_sync_error(&error) {
                return update_from_bundle(ctx, Some(connection), trigger, None);
            }
            if matches!(error, SyncError::Paused) {
                return update_from_bundle(
                    ctx,
                    Some(connection),
                    trigger,
                    Some(no_network_outcome(CloudSyncOutcomeKind::Paused, "同步已暂停")),
                );
            }
            let failure = classify_sync_error(backend, &error);
            let (backoff_until_ms, attempts) = if failure.retryable {
                let previous = if manual {
                    0
                } else {
                    read_persisted_failure(&previous_state).2
                };
                let seed = backoff_seed(&ctx.library_id, previous);
                let (until, attempts) =
                    next_backoff_until(now_ms, previous, Some(&error), seed);
                (Some(until), attempts)
            } else {
                (None, 0)
            };
            record_failure_record(ctx, &failure, backoff_until_ms, attempts);
            update_from_bundle(ctx, Some(connection), trigger, None)
        }
    }
}

pub(super) fn sync_with_connection(
    ctx: &CloudSyncContext,
    connection: CloudConnectionConfig,
    manual: bool,
    trigger: CloudSyncTrigger,
    now_ms: i64,
) -> CloudSyncUpdate {
    if ctx.is_cancelled() {
        return update_from_bundle(ctx, Some(connection), trigger, None);
    }
    if ctx.is_paused() {
        return update_from_bundle(
            ctx,
            Some(connection),
            trigger,
            Some(no_network_outcome(CloudSyncOutcomeKind::Paused, "同步已暂停")),
        );
    }
    if let Err(update) = sync_guard_update(ctx, connection.clone(), trigger, manual, now_ms) {
        return update;
    }
    let (remote, engine) = match prepare_remote(ctx, &connection, trigger, now_ms) {
        Ok(pair) => pair,
        Err(update) => return update,
    };
    run_sync_engine(
        ctx,
        connection,
        manual,
        trigger,
        now_ms,
        remote.as_ref(),
        &engine,
    )
}

/// 自动/定时 tick：没有待同步本地改动时先做轻量只读 head 检查，不扫描图库、不占 busy；
/// 远端 head 与本地 `state.last_head` 相同直接更新检查时间/状态；不同或存在待同步
/// 本地改动时才走全量 `sync_once`。
pub fn tick(
    ctx: &CloudSyncContext,
    pending_local_change: bool,
    force_full: bool,
    now_ms: i64,
) -> CloudSyncUpdate {
    let trigger = CloudSyncTrigger::AutoSync;
    let Some(connection) = load_connection(&ctx.config_dir, &ctx.library_id) else {
        return update_from_bundle(ctx, None, trigger, None);
    };
    if ctx.is_cancelled() {
        return update_from_bundle(ctx, Some(connection), trigger, None);
    }
    if ctx.is_paused() {
        return update_from_bundle(
            ctx,
            Some(connection),
            trigger,
            Some(no_network_outcome(CloudSyncOutcomeKind::Paused, "同步已暂停")),
        );
    }
    if pending_local_change || force_full {
        return sync_with_connection(ctx, connection, false, trigger, now_ms);
    }
    let mut state = match sync_guard_update(ctx, connection.clone(), trigger, false, now_ms) {
        Ok(state) => state,
        Err(update) => return update,
    };
    let (remote, engine) = match prepare_remote(ctx, &connection, trigger, now_ms) {
        Ok(pair) => pair,
        Err(update) => return update,
    };
    match engine.remote_head(remote.as_ref()) {
        Ok(Some(remote_head))
            if state.last_head.as_ref() == Some(&remote_head) =>
        {
            if ctx.is_cancelled() {
                return update_from_bundle(ctx, Some(connection), trigger, None);
            }
            state.last_sync_ms = Some(now_ms);
            state.last_sync_summary = Some("已是最新".to_string());
            state.last_error = None;
            write_persisted_failure(&mut state, None, None, 0);
            save_bundle_state(ctx, &state);
            let outcome = CloudSyncOutcomeSummary {
                kind: CloudSyncOutcomeKind::UpToDate,
                summary: "已是最新".to_string(),
                seq: Some(remote_head.seq),
                conflicts: 0,
            };
            update_from_bundle(ctx, Some(connection), trigger, Some(outcome))
        }
        Ok(remote_head) => {
            let _ = remote_head;
            run_sync_engine(
                ctx,
                connection,
                false,
                trigger,
                now_ms,
                remote.as_ref(),
                &engine,
            )
        }
        Err(error) => {
            if is_cancelled_sync_error(&error) {
                return update_from_bundle(ctx, Some(connection), trigger, None);
            }
            let backend = connection.kind().sync_backend();
            let failure = classify_sync_error(backend, &error);
            let (backoff_until_ms, attempts) = if failure.retryable {
                let previous = read_persisted_failure(&state).2;
                let seed = backoff_seed(&ctx.library_id, previous);
                let (until, attempts) =
                    next_backoff_until(now_ms, previous, Some(&error), seed);
                (Some(until), attempts)
            } else {
                (None, 0)
            };
            record_failure_record(ctx, &failure, backoff_until_ms, attempts);
            update_from_bundle(ctx, Some(connection), trigger, None)
        }
    }
}

/// 执行一次同步（`manual = true` 重置退避；暂停/关闭/退避未到零网络请求）。
pub fn sync_now(
    ctx: &CloudSyncContext,
    manual: bool,
    trigger: CloudSyncTrigger,
    now_ms: i64,
) -> CloudSyncUpdate {
    let Some(connection) = load_connection(&ctx.config_dir, &ctx.library_id) else {
        return update_from_bundle(ctx, None, trigger, None);
    };
    sync_with_connection(ctx, connection, manual, trigger, now_ms)
}

/// 修改同步开关/暂停/视频开关；关闭或暂停后零网络请求；启用/恢复/切视频开关触发一次同步。
pub fn set_options(
    ctx: &CloudSyncContext,
    enabled: bool,
    paused: bool,
    sync_videos: bool,
    now_ms: i64,
) -> CloudSyncUpdate {
    let paths = ctx.paths();
    let mut state = paths
        .load_state()
        .unwrap_or_else(|_| LibrarySyncState::new(ctx.library_id.clone()));
    let changed = state.sync_enabled != enabled
        || state.paused != paused
        || state.sync_scope.videos != sync_videos;
    state.sync_enabled = enabled;
    state.paused = paused;
    state.sync_scope.videos = sync_videos;
    let running = enabled && !paused;
    if changed && running {
        state.last_error = None;
        write_persisted_failure(&mut state, None, None, 0);
    } else if !running {
        state.last_error = None;
        write_persisted_failure(&mut state, None, None, 0);
    }
    save_bundle_state(ctx, &state);
    let connection = load_connection(&ctx.config_dir, &ctx.library_id);
    if changed && running && connection.is_some() {
        return sync_now(ctx, true, CloudSyncTrigger::SetOptions, now_ms);
    }
    update_from_bundle(ctx, connection, CloudSyncTrigger::SetOptions, None)
}

/// 断开连接：先删系统凭据，成功后再删 connection.json 并关闭同步；任一步失败都
/// 如实记录人话错误并保留可重试状态，绝不出现「配置已删但凭据残留且无提示」。
pub fn disconnect(ctx: &CloudSyncContext, now_ms: i64) -> CloudSyncUpdate {
    let connection = load_connection(&ctx.config_dir, &ctx.library_id);
    if let Some(connection) = connection {
        let account = secret_account_for(ctx.edition, &ctx.library_id, &connection);
        if let Err(error) = ctx.store.delete(&account) {
            let failure = CloudFailure {
                kind: CloudFailureKind::Other,
                message: format!("删除系统凭据失败：{error}。连接仍保留，请重试断开。"),
                retryable: true,
            };
            record_failure_record(ctx, &failure, None, 0);
            return update_from_bundle(
                ctx,
                Some(connection),
                CloudSyncTrigger::Disconnect,
                None,
            );
        }
        if let Err(error) = delete_connection(&ctx.config_dir, &ctx.library_id) {
            let failure = CloudFailure {
                kind: CloudFailureKind::Other,
                message: format!(
                    "已删除系统凭据，但删除本地连接配置失败：{error}。请重试断开。"
                ),
                retryable: true,
            };
            record_failure_record(ctx, &failure, None, 0);
            return update_from_bundle(
                ctx,
                Some(connection),
                CloudSyncTrigger::Disconnect,
                None,
            );
        }
    }
    let paths = ctx.paths();
    if let Ok(mut state) = paths.load_state() {
        state.sync_enabled = false;
        state.paused = false;
        state.sync_start = SyncStartState::NotStarted;
        state.last_error = None;
        state.skipped_oversize.clear();
        write_persisted_failure(&mut state, None, None, 0);
        save_bundle_state(ctx, &state);
    }
    let _ = paths.clear_progress();
    refresh_with_trigger(ctx, CloudSyncTrigger::Disconnect, now_ms)
}

/// 切库时清理旧图库的断点进度文件（失败静默；不触碰图库目录）。
pub fn clear_library_progress(edition: Edition, library_id: &str) {
    if library_id.trim().is_empty() {
        return;
    }
    if let Some(config_dir) = fullfold_core::config::paths::config_dir_for(edition) {
        let _ = SyncPaths::for_library(config_dir, library_id).clear_progress();
    }
}

/// 部署令牌无效文案（与原型一致）。
pub const DEPLOY_INVALID_TOKEN_MESSAGE: &str = "令牌无效，请重新生成。";
/// 部署中断文案（与原型一致）。
pub const DEPLOY_INTERRUPTED_MESSAGE: &str = "部署中断，请检查网络后重试。";

pub use super::cloud_sync_deploy::{
    checkpoint_has_progress, delete_deploy_checkpoint, deploy_checkpoint_path,
    deploy_error_message, load_deploy_checkpoint, save_deploy_checkpoint,
};
pub use super::cloud_sync_deploy_checkpoint::DEPLOY_ALREADY_INITIALIZED_MESSAGE;
pub use super::cloud_sync_deploy_state::pending_secret_account_for;

pub use super::cloud_sync_more::{
    conflict_detail, download_video, history, resolve_conflict, resolve_conflict_and_sync,
    restore_version, undo_resolution, undo_resolution_and_refresh, version_article_preview,
};
pub use super::cloud_sync_selfhost::{
    create_pairing_code, execute_selfhost_job, reveal_connection_key, selfhost_health,
    selfhost_pair, selfhost_setup, selfhost_unavailable_msg,
};

pub use super::cloud_sync_scope::{capacity, defer_scope, set_scope, start_sync};
