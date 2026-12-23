//! 云同步冲突解决/撤销、版本历史、历史恢复与按需视频下载（`cloud_sync` 的细分模块）。

use std::path::PathBuf;

use fullfold_core::sync::{
    ConflictChoice, ConflictDetail, ConflictResolution, LibrarySyncState, SyncBackend, VersionEntry,
};

use super::cloud_sync::{
    build_remote_checked, clear_failure_record, describe_sync_error, load_secret_for, open_engine,
    outcome_summary, record_failure_record, refresh_with_trigger, sync_now, update_from_bundle,
    CloudSyncContext,
};
use crate::state::cloud_sync::{
    backoff_seed, classify_sync_error, load_connection, next_backoff_until, CloudFailure,
    CloudSyncTrigger, CloudSyncUpdate,
};

/// 读取一条冲突详情（记录全文 + 词级差异；只读本地与库外记录，不联网）。
pub fn conflict_detail(
    ctx: &CloudSyncContext,
    id: &str,
) -> Result<Option<ConflictDetail>, String> {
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
    engine
        .version_history(remote_box.as_ref(), now_ms)
        .map_err(|error| describe_sync_error(backend, &error))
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
    let secret = match load_secret_for(ctx, &connection) {
        Ok(secret) => secret,
        Err(failure) => {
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
            let message = failure.message.clone();
            record_failure_record(ctx, &failure, None, 0);
            let update = update_from_bundle(ctx, Some(connection), CloudSyncTrigger::RestoreVersion, None);
            return (update, Err(message));
        }
    };
    let engine = match open_engine(ctx) {
        Ok(engine) => engine,
        Err(error) => {
            let failure = CloudFailure::other(error.human_message());
            let message = failure.message.clone();
            record_failure_record(ctx, &failure, None, 0);
            let update = update_from_bundle(ctx, Some(connection), CloudSyncTrigger::RestoreVersion, None);
            return (update, Err(message));
        }
    };
    match engine.restore_version(remote.as_ref(), commit, now_ms) {
        Ok(outcome) => {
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
    let Some(connection) = load_connection(&ctx.config_dir, &ctx.library_id) else {
        return Err("尚未连接云同步。".to_string());
    };
    let secret = load_secret_for(ctx, &connection).map_err(|failure| failure.message)?;
    let backend = connection.kind().sync_backend();
    let remote = build_remote_checked(ctx, &connection, &secret)
        .map_err(|failure| failure.message)?;
    let engine = open_engine(ctx).map_err(|error| describe_sync_error(backend, &error))?;
    engine
        .download_video_on_demand(remote.as_ref(), item_id, now_ms)
        .map_err(|error| describe_sync_error(backend, &error))
}
