//! 同步范围显式开始门、稍后设置与容量查询（`cloud_sync` 的细分模块）。

#![cfg(not(target_family = "wasm"))]

use std::sync::atomic::Ordering;

use fullfold_core::sync::{
    LibrarySyncState, SyncBackend, SyncCapacity, SyncScope, SyncStartState,
};

use super::cloud_sync::{
    build_remote_checked, describe_sync_error, is_cancelled_sync_error, load_secret_for,
    open_engine, sync_with_connection, CloudSyncContext,
};
use crate::state::cloud_sync::{
    load_connection, write_persisted_failure, CloudFailure, CloudSyncTrigger, CloudSyncUpdate,
    CANCELLED_MESSAGE,
};
use super::cloud_sync_more::{save_bundle_state, update_from_bundle};

/// 明确开始同步：持久化所选范围与 `Started` 门，随后立即按范围同步一次。
///
/// 未选择任何分类或尚未连接时不放行（保持零上传，记录人话提示）。
pub fn start_sync(
    ctx: &CloudSyncContext,
    scope: SyncScope,
    now_ms: i64,
) -> CloudSyncUpdate {
    let connection = load_connection(&ctx.config_dir, &ctx.library_id);
    if !scope.any_selected() {
        if let Ok(mut state) = ctx.paths().load_state() {
            let failure = CloudFailure::other("请至少选择一类内容。");
            state.last_error = Some(failure.message.clone());
            write_persisted_failure(&mut state, Some(&failure), None, 0);
            save_bundle_state(ctx, &state);
        }
        return update_from_bundle(ctx, connection, CloudSyncTrigger::SetOptions, None);
    }
    let Some(connection) = connection else {
        return update_from_bundle(ctx, None, CloudSyncTrigger::SetOptions, None);
    };
    let paths = ctx.paths();
    let mut state = paths
        .load_state()
        .unwrap_or_else(|_| LibrarySyncState::new(ctx.library_id.clone()));
    state.sync_scope = scope;
    state.sync_start = SyncStartState::Started;
    state.sync_enabled = true;
    state.paused = false;
    state.last_error = None;
    write_persisted_failure(&mut state, None, None, 0);
    save_bundle_state(ctx, &state);
    ctx.pause.store(false, Ordering::SeqCst);
    sync_with_connection(ctx, connection, true, CloudSyncTrigger::SetOptions, now_ms)
}

/// 「稍后设置」：记住勾选但保持未开始（零上传；重启后也不会自动上传）。
pub fn defer_scope(
    ctx: &CloudSyncContext,
    scope: SyncScope,
    _now_ms: i64,
) -> CloudSyncUpdate {
    let paths = ctx.paths();
    let mut state = paths
        .load_state()
        .unwrap_or_else(|_| LibrarySyncState::new(ctx.library_id.clone()));
    state.sync_scope = scope;
    state.sync_start = if scope.any_selected() {
        SyncStartState::Deferred
    } else {
        SyncStartState::NotStarted
    };
    state.last_error = None;
    write_persisted_failure(&mut state, None, None, 0);
    save_bundle_state(ctx, &state);
    let connection = load_connection(&ctx.config_dir, &ctx.library_id);
    update_from_bundle(ctx, connection, CloudSyncTrigger::SetOptions, None)
}

/// 更新范围勾选：已开始则保存后按新范围同步；未开始则保持门关闭并记住选择。
pub fn set_scope(
    ctx: &CloudSyncContext,
    scope: SyncScope,
    now_ms: i64,
) -> CloudSyncUpdate {
    let paths = ctx.paths();
    let mut state = paths
        .load_state()
        .unwrap_or_else(|_| LibrarySyncState::new(ctx.library_id.clone()));
    let started = state.sync_started();
    state.sync_scope = scope;
    if !scope.any_selected() {
        // 已 Started 库收到全不选：拒绝保持 Started，落回 NotStarted（零上传）。
        state.sync_start = SyncStartState::NotStarted;
    } else if !started {
        state.sync_start = SyncStartState::Deferred;
    }
    state.last_error = None;
    write_persisted_failure(&mut state, None, None, 0);
    save_bundle_state(ctx, &state);
    let connection = load_connection(&ctx.config_dir, &ctx.library_id);
    if started
        && scope.any_selected()
        && state.sync_enabled
        && !state.paused
        && !ctx.is_paused()
    {
        if let Some(connection) = connection {
            return sync_with_connection(ctx, connection, true, CloudSyncTrigger::SetOptions, now_ms);
        }
    }
    update_from_bundle(ctx, connection, CloudSyncTrigger::SetOptions, None)
}

/// 容量与预计上传估算：本地分类统计 + 预计上传 + 云端已用（未知为 `None`，不阻断）。
///
/// 只做只读查询（不 PUT/不写图库）；远端不可达或密钥缺失时云端已用为 `None`。
pub fn capacity(
    ctx: &CloudSyncContext,
    scope: SyncScope,
    _now_ms: i64,
) -> Result<SyncCapacity, String> {
    if ctx.is_cancelled() {
        return Err(CANCELLED_MESSAGE.to_string());
    }
    let connection = load_connection(&ctx.config_dir, &ctx.library_id);
    let backend = connection
        .as_ref()
        .map(|conn| conn.kind().sync_backend())
        .unwrap_or(SyncBackend::S3);
    let engine = open_engine(ctx).map_err(|error| describe_sync_error(backend, &error))?;
    let remote = connection.and_then(|conn| {
        let secret = load_secret_for(ctx, &conn).ok()?;
        build_remote_checked(ctx, &conn, &secret).ok()
    });
    match engine.capacity(remote.as_deref(), scope) {
        Ok(capacity) => Ok(capacity),
        Err(error) if is_cancelled_sync_error(&error) || ctx.is_cancelled() => {
            Err(CANCELLED_MESSAGE.to_string())
        }
        Err(error) => Err(describe_sync_error(backend, &error)),
    }
}

