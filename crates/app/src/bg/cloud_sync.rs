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
    ConflictRecordDraft, LibrarySyncState, RemoteError, RemoteErrorKind, S3Config, S3Remote,
    SyncBackend, SyncEngine, SyncError, SyncOutcomeStatus, SyncPaths, SyncRemote, WebDavConfig,
    WebDavRemote,
};

use crate::platform::secrets::{CloudSecretStore, SecretStore};
pub use crate::state::cloud_sync::*;
pub use super::cloud_sync_runtime::{
    CloudContextFactory, CloudMsgSink, CloudScheduler, CLOUD_SHUTDOWN_WAIT,
};
pub(super) use super::cloud_sync_runtime::{
    is_cancelled_sync_error, no_network_outcome, outcome_summary,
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
        }
    }

    /// 绑定外部取消标记（后台运行器同一库代次共享一个标记）。
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = cancel;
        self
    }

    /// 当前取消标记是否已置位。
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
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

/// 生产远端构造器：按连接类型构造 S3 / WebDAV；自部署返回明确人话。
pub fn default_remote_factory() -> RemoteFactory {
    Arc::new(build_remote)
}

/// 按配置与密钥构造核心同步远端。
pub fn build_remote(
    config: &CloudConnectionConfig,
    secret: &CloudSecret,
) -> Result<Box<dyn SyncRemote>, RemoteError> {
    match (config, secret) {
        (
            CloudConnectionConfig::S3 {
                endpoint,
                bucket,
                region,
                prefix,
                path_style,
                ..
            },
            CloudSecret::S3 {
                access_key_id,
                secret_key,
            },
        ) => {
            let mut s3 = S3Config::new(
                endpoint.trim(),
                bucket.trim(),
                access_key_id.trim(),
                secret_key.as_str(),
            )
            .with_region(if region.trim().is_empty() {
                "auto"
            } else {
                region.trim()
            })
            .with_prefix(prefix.as_str());
            if let Some(path_style) = path_style {
                s3 = s3.with_path_style(*path_style);
            }
            Ok(Box::new(S3Remote::new(s3)?))
        }
        (
            CloudConnectionConfig::WebDav {
                url, directory, ..
            },
            CloudSecret::WebDav { username, password },
        ) => {
            let dav = WebDavConfig::new(url.trim(), username.trim(), password.as_str())
                .with_directory(directory.as_str());
            Ok(Box::new(WebDavRemote::new(dav)?))
        }
        (CloudConnectionConfig::SelfHosted { .. }, CloudSecret::SelfHosted { .. }) => Err(
            RemoteError::new(RemoteErrorKind::Config(
                "自部署服务端将在后续版本接入。".to_string(),
            )),
        ),
        _ => Err(RemoteError::new(RemoteErrorKind::Config(
            "凭据类型与连接方式不匹配，请重新填写。".to_string(),
        ))),
    }
}

pub(super) fn describe_sync_error(backend: SyncBackend, error: &SyncError) -> String {
    match error {
        SyncError::Remote(remote) => remote.human_message_for(backend),
        other => other.to_string(),
    }
}

/// 读取状态、冲突与持久化的失败/退避信息。
struct StateBundle {
    state: LibrarySyncState,
    conflicts: Vec<ConflictRecordDraft>,
    failure: Option<CloudFailure>,
    backoff_until_ms: Option<i64>,
    backoff_attempts: u32,
}

fn load_bundle(ctx: &CloudSyncContext) -> StateBundle {
    let paths = ctx.paths();
    let state = paths
        .load_state()
        .unwrap_or_else(|_| LibrarySyncState::new(ctx.library_id.clone()));
    let mut conflicts: Vec<ConflictRecordDraft> = paths
        .list_conflicts()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|path| std::fs::read(path).ok())
        .filter_map(|bytes| serde_json::from_slice::<ConflictRecordDraft>(&bytes).ok())
        .collect();
    conflicts.sort_by(|a, b| {
        a.created_ms
            .cmp(&b.created_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
    let (failure, backoff_until_ms, backoff_attempts) = read_persisted_failure(&state);
    StateBundle {
        state,
        conflicts,
        failure,
        backoff_until_ms,
        backoff_attempts,
    }
}

fn snapshot_from_bundle(
    ctx: &CloudSyncContext,
    connection: Option<CloudConnectionConfig>,
    bundle: StateBundle,
    syncing: bool,
) -> CloudSyncSnapshot {
    CloudSyncSnapshot {
        library_gen: ctx.library_gen,
        library_id: ctx.library_id.clone(),
        connection,
        enabled: bundle.state.sync_enabled,
        paused: bundle.state.paused,
        sync_videos: bundle.state.sync_videos,
        last_sync_ms: bundle.state.last_sync_ms,
        last_sync_summary: bundle.state.last_sync_summary.clone(),
        last_error: bundle.state.last_error.clone(),
        recent_log: bundle.state.log.clone(),
        open_conflicts: bundle.conflicts,
        syncing,
        last_failure: bundle.failure,
        backoff_until_ms: bundle.backoff_until_ms,
        backoff_attempts: bundle.backoff_attempts,
    }
}

pub(super) fn update_from_bundle(
    ctx: &CloudSyncContext,
    connection: Option<CloudConnectionConfig>,
    trigger: CloudSyncTrigger,
    outcome: Option<CloudSyncOutcomeSummary>,
) -> CloudSyncUpdate {
    let bundle = load_bundle(ctx);
    CloudSyncUpdate {
        snapshot: snapshot_from_bundle(ctx, connection, bundle, false),
        outcome,
        trigger,
    }
}

fn save_bundle_state(ctx: &CloudSyncContext, state: &LibrarySyncState) {
    let _ = ctx.paths().save_state(state);
}

pub(super) fn clear_failure_record(ctx: &CloudSyncContext) {
    let paths = ctx.paths();
    if let Ok(mut state) = paths.load_state() {
        state.last_error = None;
        write_persisted_failure(&mut state, None, None, 0);
        save_bundle_state(ctx, &state);
    }
}

pub(super) fn record_failure_record(
    ctx: &CloudSyncContext,
    failure: &CloudFailure,
    backoff_until_ms: Option<i64>,
    attempts: u32,
) {
    let paths = ctx.paths();
    let mut state = paths
        .load_state()
        .unwrap_or_else(|_| LibrarySyncState::new(ctx.library_id.clone()));
    state.last_error = Some(failure.message.clone());
    write_persisted_failure(&mut state, Some(failure), backoff_until_ms, attempts);
    save_bundle_state(ctx, &state);
}

/// 刷新当前库连接/状态/日志/冲突（零网络请求）。
pub fn refresh(ctx: &CloudSyncContext, now_ms: i64) -> CloudSyncUpdate {
    refresh_with_trigger(ctx, CloudSyncTrigger::Refresh, now_ms)
}

/// 刷新并指定触发来源。
pub fn refresh_with_trigger(
    ctx: &CloudSyncContext,
    trigger: CloudSyncTrigger,
    _now_ms: i64,
) -> CloudSyncUpdate {
    let connection = load_connection(&ctx.config_dir, &ctx.library_id);
    update_from_bundle(ctx, connection, trigger, None)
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
    connection
        .validate()
        .map_err(|message| CloudFailure {
            kind: CloudFailureKind::Other,
            message,
            retryable: false,
        })?;
    let backend = connection.kind().sync_backend();
    let inner = (ctx.remote_factory)(connection, secret)
        .map_err(|error| classify_remote_error(backend, &error))?;
    Ok(super::cloud_sync_runtime::wrap_cancellable(
        inner,
        ctx.cancel.clone(),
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
    config.validate()?;
    secret.validate_for(config.kind())?;
    let remote = build_remote_checked(ctx, config, secret)
        .map_err(|failure| failure.message)?;
    let backend = config.kind().sync_backend();
    remote
        .test_connection()
        .map_err(|error| error.human_message_for(backend))?;
    Ok("连接成功，可以开始同步了。".to_string())
}

/// 保存连接（非密配置 + 系统凭据存储）并触发首次/立即同步。
///
/// 写入顺序保证旧连接不丢：先写新凭据 → 删除旧连接凭据（失败则回滚新凭据并保留旧连接）
/// → 最后原子写 `connection.json`（失败则清理新凭据并尽量恢复旧凭据）。
#[allow(clippy::too_many_arguments)]
pub fn save_connection_and_sync(
    ctx: &CloudSyncContext,
    config: &CloudConnectionConfig,
    secret: &CloudSecret,
    sync_videos: bool,
    now_ms: i64,
) -> Result<CloudSyncUpdate, String> {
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
    state.sync_videos = sync_videos;
    state.last_error = None;
    write_persisted_failure(&mut state, None, None, 0);
    save_bundle_state(ctx, &state);
    Ok(sync_with_connection(
        ctx,
        config.clone(),
        true,
        CloudSyncTrigger::SaveConnection,
        now_ms,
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
    if state.paused {
        return Err(update_from_bundle(
            ctx,
            Some(connection),
            trigger,
            Some(no_network_outcome(CloudSyncOutcomeKind::Paused, "同步已暂停")),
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
            let failure = CloudFailure::other(error.human_message());
            record_failure_record(ctx, &failure, None, 0);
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
    match engine.sync_once(remote, now_ms) {
        Ok(outcome) => {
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

fn sync_with_connection(
    ctx: &CloudSyncContext,
    connection: CloudConnectionConfig,
    manual: bool,
    trigger: CloudSyncTrigger,
    now_ms: i64,
) -> CloudSyncUpdate {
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
        || state.sync_videos != sync_videos;
    state.sync_enabled = enabled;
    state.paused = paused;
    state.sync_videos = sync_videos;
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
        state.last_error = None;
        write_persisted_failure(&mut state, None, None, 0);
        save_bundle_state(ctx, &state);
    }
    refresh_with_trigger(ctx, CloudSyncTrigger::Disconnect, now_ms)
}

pub use super::cloud_sync_more::{
    conflict_detail, download_video, history, resolve_conflict, resolve_conflict_and_sync,
    restore_version, undo_resolution, undo_resolution_and_refresh,
};
