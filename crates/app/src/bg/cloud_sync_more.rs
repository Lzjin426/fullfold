//! 云同步冲突解决/撤销、版本历史、历史恢复与按需视频下载（`cloud_sync` 的细分模块）。

use std::path::PathBuf;

use fullfold_core::sync::{
    ConflictChoice, ConflictDetail, ConflictRecordDraft, ConflictResolution, LibrarySyncState,
    SyncBackend, VersionEntry, VersionPreview,
};

use super::cloud_sync::{
    build_remote_checked, describe_sync_error, load_secret_for, open_engine, outcome_summary,
    sync_now, CloudSyncContext,
};
use crate::state::cloud_sync::{
    backoff_seed, classify_sync_error, is_cancelled_failure, is_cancelled_sync_error,
    load_connection, next_backoff_until, read_persisted_failure, secret_key_hint,
    write_persisted_failure, CloudBackendKind, CloudConnectionConfig, CloudFailure,
    CloudSyncOutcomeSummary, CloudSyncSnapshot, CloudSyncTrigger, CloudSyncUpdate,
    CANCELLED_MESSAGE,
};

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
    // 仅自部署连接计算脱敏尾号；读取失败不影响快照，明文密钥绝不进入快照。
    let key_hint = connection.as_ref().and_then(|conn| {
        if conn.kind() != CloudBackendKind::SelfHosted || ctx.is_cancelled() {
            return None;
        }
        load_secret_for(ctx, conn)
            .ok()
            .and_then(|secret| secret_key_hint(&secret))
    });
    CloudSyncSnapshot {
        library_gen: ctx.library_gen,
        library_id: ctx.library_id.clone(),
        connection,
        key_hint,
        enabled: bundle.state.sync_enabled,
        paused: bundle.state.paused,
        sync_videos: bundle.state.sync_scope.videos,
        sync_scope: bundle.state.sync_scope,
        sync_start: bundle.state.sync_start,
        last_sync_ms: bundle.state.last_sync_ms,
        last_sync_summary: bundle.state.last_sync_summary.clone(),
        last_error: bundle.state.last_error.clone(),
        recent_log: bundle.state.log.clone(),
        open_conflicts: bundle.conflicts,
        syncing,
        last_failure: bundle.failure,
        backoff_until_ms: bundle.backoff_until_ms,
        backoff_attempts: bundle.backoff_attempts,
        skipped_oversize: bundle.state.skipped_oversize.clone(),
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

pub(super) fn save_bundle_state(ctx: &CloudSyncContext, state: &LibrarySyncState) {
    let _ = ctx.paths().save_state(state);
}

pub(super) fn clear_failure_record(ctx: &CloudSyncContext) {
    if ctx.is_cancelled() {
        return;
    }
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
    if ctx.is_cancelled() || is_cancelled_failure(failure) {
        return;
    }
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

/// 读取一条冲突详情（记录全文 + 词级差异；只读本地与库外记录，不联网）。
pub fn conflict_detail(
    ctx: &CloudSyncContext,
    id: &str,
) -> Result<Option<ConflictDetail>, String> {
    if ctx.is_cancelled() {
        return Err(CANCELLED_MESSAGE.to_string());
    }
    let engine = open_engine(ctx).map_err(|error| describe_sync_error(SyncBackend::S3, &error))?;
    engine
        .read_conflict(id)
        .map_err(|error| describe_sync_error(SyncBackend::S3, &error))
}

/// 解决一条冲突（只写本地与库外记录，不联网）。
pub fn resolve_conflict(
    ctx: &CloudSyncContext,
    id: &str,
    choice: ConflictChoice,
    now_ms: i64,
) -> Result<ConflictResolution, String> {
    if ctx.is_cancelled() {
        return Err(CANCELLED_MESSAGE.to_string());
    }
    let engine = open_engine(ctx).map_err(|error| describe_sync_error(SyncBackend::S3, &error))?;
    engine
        .resolve_conflict(id, choice, now_ms)
        .map_err(|error| describe_sync_error(SyncBackend::S3, &error))
}

/// 解决冲突后立即同步收敛（尊重暂停/关闭；清零退避）。返回解析结果与同步更新。
pub fn resolve_conflict_and_sync(
    ctx: &CloudSyncContext,
    id: &str,
    choice: ConflictChoice,
    now_ms: i64,
) -> (Result<ConflictResolution, String>, Option<CloudSyncUpdate>) {
    if ctx.is_cancelled() {
        return (Err(CANCELLED_MESSAGE.to_string()), None);
    }
    match resolve_conflict(ctx, id, choice, now_ms) {
        Ok(resolution) => {
            let update = sync_now(ctx, true, CloudSyncTrigger::ResolveConflict, now_ms);
            (Ok(resolution), Some(update))
        }
        Err(message) => (Err(message), None),
    }
}

/// 撤销 10 秒内的冲突解决（返回是否撤销成功）。
pub fn undo_resolution(
    ctx: &CloudSyncContext,
    token: &str,
    now_ms: i64,
) -> Result<bool, String> {
    if ctx.is_cancelled() {
        return Err(CANCELLED_MESSAGE.to_string());
    }
    let engine = open_engine(ctx).map_err(|error| describe_sync_error(SyncBackend::S3, &error))?;
    engine
        .undo_conflict_resolution(token, now_ms)
        .map_err(|error| describe_sync_error(SyncBackend::S3, &error))
}

/// 撤销冲突解决并刷新快照。
pub fn undo_resolution_and_refresh(
    ctx: &CloudSyncContext,
    token: &str,
    now_ms: i64,
) -> (Result<bool, String>, Option<CloudSyncUpdate>) {
    if ctx.is_cancelled() {
        return (Err(CANCELLED_MESSAGE.to_string()), None);
    }
    match undo_resolution(ctx, token, now_ms) {
        Ok(done) => {
            let update = refresh_with_trigger(ctx, CloudSyncTrigger::UndoResolution, now_ms);
            (Ok(done), Some(update))
        }
        Err(message) => (Err(message), None),
    }
}

fn local_history(entries: &[fullfold_core::sync::HistoryEntry], head: Option<&str>) -> Vec<VersionEntry> {
    let mut out: Vec<VersionEntry> = entries
        .iter()
        .map(|entry| VersionEntry {
            commit: entry.commit.clone(),
            tree: entry.tree.clone(),
            time_ms: entry.time_ms,
            device: entry.device.clone(),
            device_name: entry.device_name.clone(),
            message: entry.message.clone(),
            summary: entry.summary.clone(),
            current: head == Some(entry.commit.as_str()),
        })
        .collect();
    out.sort_by(|a, b| {
        b.time_ms
            .cmp(&a.time_ms)
            .then_with(|| b.commit.cmp(&a.commit))
    });
    out.truncate(200);
    out
}

/// 版本历史：`remote = false` 只读本地历史索引（零网络）；`true` 沿远端提交链回溯。
pub fn history(ctx: &CloudSyncContext, remote: bool, now_ms: i64) -> Result<Vec<VersionEntry>, String> {
    if ctx.is_cancelled() {
        return Err(CANCELLED_MESSAGE.to_string());
    }
    let paths = ctx.paths();
    let state = paths
        .load_state()
        .unwrap_or_else(|_| LibrarySyncState::new(ctx.library_id.clone()));
    if !remote {
        let head = state.last_head.as_ref().map(|head| head.commit.as_str());
        return Ok(local_history(&state.history, head));
    }
    let Some(connection) = load_connection(&ctx.config_dir, &ctx.library_id) else {
        return Err("尚未连接云同步。".to_string());
    };
    let secret = load_secret_for(ctx, &connection).map_err(|failure| failure.message)?;
    let backend = connection.kind().sync_backend();
    let remote_box = build_remote_checked(ctx, &connection, &secret)
        .map_err(|failure| failure.message)?;
    let engine = open_engine(ctx).map_err(|error| describe_sync_error(backend, &error))?;
    match engine.version_history(remote_box.as_ref(), now_ms) {
        Ok(entries) => Ok(entries),
        Err(error) if is_cancelled_sync_error(&error) || ctx.is_cancelled() => {
            Err(CANCELLED_MESSAGE.to_string())
        }
        Err(error) => Err(describe_sync_error(backend, &error)),
    }
}

/// 只读预览某历史提交里当前文章的正文（不写盘、不改同步状态）。
pub fn version_article_preview(
    ctx: &CloudSyncContext,
    commit: &str,
    item_id: &str,
    now_ms: i64,
) -> Result<Option<VersionPreview>, String> {
    if ctx.is_cancelled() {
        return Err(CANCELLED_MESSAGE.to_string());
    }
    let Some(connection) = load_connection(&ctx.config_dir, &ctx.library_id) else {
        return Err("尚未连接云同步。".to_string());
    };
    let secret = load_secret_for(ctx, &connection).map_err(|failure| failure.message)?;
    let backend = connection.kind().sync_backend();
    let remote_box = build_remote_checked(ctx, &connection, &secret)
        .map_err(|failure| failure.message)?;
    let engine = open_engine(ctx).map_err(|error| describe_sync_error(backend, &error))?;
    match engine.version_article_preview(remote_box.as_ref(), commit, item_id, now_ms) {
        Ok(preview) => Ok(preview),
        Err(error) if is_cancelled_sync_error(&error) || ctx.is_cancelled() => {
            Err(CANCELLED_MESSAGE.to_string())
        }
        Err(error) => Err(describe_sync_error(backend, &error)),
    }
}

/// 恢复到指定历史版本（写新提交、保留旧历史），并返回同步更新与结果摘要/错误。
pub fn restore_version(
    ctx: &CloudSyncContext,
    commit: &str,
    now_ms: i64,
) -> (CloudSyncUpdate, Result<String, String>) {
    let Some(connection) = load_connection(&ctx.config_dir, &ctx.library_id) else {
        let update = update_from_bundle(ctx, None, CloudSyncTrigger::RestoreVersion, None);
        return (update, Err("尚未连接云同步。".to_string()));
    };
    if ctx.is_cancelled() {
        let update = update_from_bundle(ctx, Some(connection), CloudSyncTrigger::RestoreVersion, None);
        return (update, Err(CANCELLED_MESSAGE.to_string()));
    }
    let cancelled = |ctx: &CloudSyncContext, connection| {
        let update = update_from_bundle(ctx, Some(connection), CloudSyncTrigger::RestoreVersion, None);
        (update, Err(CANCELLED_MESSAGE.to_string()))
    };
    let secret = match load_secret_for(ctx, &connection) {
        Ok(secret) => secret,
        Err(failure) => {
            if ctx.is_cancelled() || is_cancelled_failure(&failure) {
                return cancelled(ctx, connection);
            }
            let message = failure.message.clone();
            record_failure_record(ctx, &failure, None, 0);
            let update = update_from_bundle(ctx, Some(connection), CloudSyncTrigger::RestoreVersion, None);
            return (update, Err(message));
        }
    };
    let backend = connection.kind().sync_backend();
    let remote = match build_remote_checked(ctx, &connection, &secret) {
        Ok(remote) => remote,
        Err(failure) => {
            if ctx.is_cancelled() || is_cancelled_failure(&failure) {
                return cancelled(ctx, connection);
            }
            let message = failure.message.clone();
            record_failure_record(ctx, &failure, None, 0);
            let update = update_from_bundle(ctx, Some(connection), CloudSyncTrigger::RestoreVersion, None);
            return (update, Err(message));
        }
    };
    let engine = match open_engine(ctx) {
        Ok(engine) => engine,
        Err(error) => {
            if ctx.is_cancelled() {
                return cancelled(ctx, connection);
            }
            let failure = CloudFailure::other(error.human_message());
            let message = failure.message.clone();
            record_failure_record(ctx, &failure, None, 0);
            let update = update_from_bundle(ctx, Some(connection), CloudSyncTrigger::RestoreVersion, None);
            return (update, Err(message));
        }
    };
    match engine.restore_version(remote.as_ref(), commit, now_ms) {
        Ok(outcome) => {
            if ctx.is_cancelled() {
                return cancelled(ctx, connection);
            }
            clear_failure_record(ctx);
            let summary = outcome_summary(&outcome.status, &outcome);
            let message = outcome.summary.clone();
            let update = update_from_bundle(
                ctx,
                Some(connection),
                CloudSyncTrigger::RestoreVersion,
                Some(summary),
            );
            (update, Ok(message))
        }
        Err(error) => {
            if is_cancelled_sync_error(&error) || ctx.is_cancelled() {
                return cancelled(ctx, connection);
            }
            let failure = classify_sync_error(backend, &error);
            let (backoff_until, attempts) = if failure.retryable {
                let seed = backoff_seed(&ctx.library_id, 0);
                let (until, attempts) = next_backoff_until(now_ms, 0, Some(&error), seed);
                (Some(until), attempts)
            } else {
                (None, 0)
            };
            let message = failure.message.clone();
            record_failure_record(ctx, &failure, backoff_until, attempts);
            let update = update_from_bundle(ctx, Some(connection), CloudSyncTrigger::RestoreVersion, None);
            (update, Err(message))
        }
    }
}

/// 按需下载指定条目的视频原文件（不依赖「同步视频」开关；不改变同步状态）。
pub fn download_video(
    ctx: &CloudSyncContext,
    item_id: &str,
    now_ms: i64,
) -> Result<Option<PathBuf>, String> {
    if ctx.is_cancelled() {
        return Err(CANCELLED_MESSAGE.to_string());
    }
    let Some(connection) = load_connection(&ctx.config_dir, &ctx.library_id) else {
        return Err("尚未连接云同步。".to_string());
    };
    let secret = load_secret_for(ctx, &connection).map_err(|failure| failure.message)?;
    let backend = connection.kind().sync_backend();
    let remote = build_remote_checked(ctx, &connection, &secret)
        .map_err(|failure| failure.message)?;
    let engine = open_engine(ctx).map_err(|error| describe_sync_error(backend, &error))?;
    match engine.download_video_on_demand(remote.as_ref(), item_id, now_ms) {
        Ok(path) => Ok(path),
        Err(error) if is_cancelled_sync_error(&error) || ctx.is_cancelled() => {
            Err(CANCELLED_MESSAGE.to_string())
        }
        Err(error) => Err(describe_sync_error(backend, &error)),
    }
}
