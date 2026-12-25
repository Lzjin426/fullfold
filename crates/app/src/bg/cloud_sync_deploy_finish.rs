//! 一键自部署完成/失败收尾（M4b2b-app）：待保存结果只重跑连接保存事务，
//! 保存失败保留待保存密钥与检查点，避免重复请求 Cloudflare 命中 already_initialized。

#![cfg(not(target_family = "wasm"))]

use std::sync::{Arc, Mutex};

use fullfold_core::sync::{
    DeployCheckpoint, DeployErrorKind, DeployFailure, DeployOutcome,
};

use super::cloud_sync::{save_connection_only, CloudMsgSink, CloudSyncContext};
use super::cloud_sync_deploy_checkpoint::{
    checkpoint_has_progress, delete_deploy_checkpoint, deploy_error_message,
    load_deploy_checkpoint, redact, save_deploy_checkpoint, DEPLOY_ALREADY_INITIALIZED_MESSAGE,
};
use super::cloud_sync_deploy_state::{
    delete_pending_secret, lock, save_pending_secret, DeployShared, PendingSave,
};
use super::cloud_sync_msgs::{CloudSyncMsg, DeployFinishedInfo};
use super::Msg;
use crate::state::cloud_sync::{
    cloud_now_ms, CloudConnectionConfig, CloudLibraryTarget, CloudSecret, CloudSyncUpdate,
};

pub(super) fn send_update(sink: &CloudMsgSink, update: CloudSyncUpdate) {
    (sink)(Msg::CloudSync(CloudSyncMsg::CloudSyncSnapshot(update)));
}

pub(super) fn send_finished(
    sink: &CloudMsgSink,
    library_gen: u64,
    result: Result<DeployFinishedInfo, String>,
    has_checkpoint: bool,
    pending_save: bool,
) {
    (sink)(Msg::CloudSync(CloudSyncMsg::CloudSyncDeployFinished {
        library_gen,
        result,
        has_checkpoint,
        pending_save,
    }));
}

pub(super) fn already_initialized_message() -> String {
    DEPLOY_ALREADY_INITIALIZED_MESSAGE.to_string()
}

/// 待保存结果对应的非密检查点（核心已返回 `setup_done`；缺失时按结果重建，仅含地址）。
pub(super) fn pending_checkpoint(
    existing: Option<DeployCheckpoint>,
    pending: &PendingSave,
) -> DeployCheckpoint {
    let mut checkpoint = existing.unwrap_or_else(|| DeployCheckpoint {
        v: 1,
        updated_ms: cloud_now_ms(),
        ..Default::default()
    });
    checkpoint.v = 1;
    checkpoint.setup_done = true;
    if checkpoint.worker_url.is_none() {
        checkpoint.worker_url = Some(pending.worker_url.clone());
    }
    checkpoint
}

/// 核心部署成功：先持久化非密检查点与钥匙串待保存项，再只跑连接保存事务。
#[allow(clippy::too_many_arguments)]
pub(super) fn handle_deploy_success(
    ctx: CloudSyncContext,
    target: CloudLibraryTarget,
    attempt: u64,
    outcome: DeployOutcome,
    secrets: &[&str],
    sink: &CloudMsgSink,
    shared: &Arc<Mutex<DeployShared>>,
    cancelled: bool,
) {
    let library_gen = target.library_gen;
    let DeployOutcome {
        checkpoint,
        worker_url,
        connection_key,
        storage,
    } = outcome;
    let pending = PendingSave {
        worker_url,
        connection_key,
        storage,
    };
    let mut scrub_list = secrets.to_vec();
    scrub_list.push(pending.connection_key.as_str());
    let still_current = {
        let mut shared_guard = lock(shared);
        if shared_guard.current_attempt == attempt && !cancelled && !ctx.is_cancelled() {
            // 持锁落盘/入钥匙串，避免与取消/切库/退出清理交错后遗留待保存密钥。
            let checkpoint = pending_checkpoint(Some(checkpoint), &pending);
            let _ = save_deploy_checkpoint(&ctx.config_dir, &ctx.library_id, &checkpoint);
            let _ = save_pending_secret(&ctx, &pending);
            shared_guard.pending = Some(pending.clone());
            shared_guard.checkpoint = Some(checkpoint);
            true
        } else {
            if shared_guard.current_attempt == attempt {
                shared_guard.current_attempt = 0;
                shared_guard.control = None;
                shared_guard.cancel = None;
                shared_guard.clear_tokens();
            }
            false
        }
    };
    if !still_current {
        return;
    }
    complete_pending_save(
        &ctx,
        &target,
        attempt,
        &pending,
        &scrub_list,
        sink,
        shared,
        false,
    );
}

/// 只重跑保存事务（写系统凭据 + 原子写 `connection.json` + 状态落盘），
/// 不请求 Cloudflare，也不在此处执行首次全量同步（由界面切运行态后派发后台队列）。
#[allow(clippy::too_many_arguments)]
pub(super) fn complete_pending_save(
    ctx: &CloudSyncContext,
    target: &CloudLibraryTarget,
    attempt: u64,
    pending: &PendingSave,
    extra_secrets: &[&str],
    sink: &CloudMsgSink,
    shared: &Arc<Mutex<DeployShared>>,
    cancelled: bool,
) {
    let library_gen = target.library_gen;
    if cancelled || ctx.is_cancelled() {
        let mut shared_guard = lock(shared);
        if shared_guard.current_attempt == attempt {
            shared_guard.current_attempt = 0;
            shared_guard.control = None;
            shared_guard.cancel = None;
            shared_guard.clear_tokens();
        }
        return;
    }
    if lock(shared).current_attempt != attempt {
        return;
    }
    let sync_videos = ctx
        .paths()
        .load_state()
        .map(|state| state.sync_videos)
        .unwrap_or(false);
    let config = CloudConnectionConfig::new_self_hosted("自部署", pending.worker_url.clone())
        .normalized();
    let secret = CloudSecret::self_hosted(pending.connection_key.clone());
    let mut scrub_list = extra_secrets.to_vec();
    scrub_list.push(pending.connection_key.as_str());
    let saved = save_connection_only(ctx, &config, &secret, sync_videos);
    match saved {
        Ok(update) => {
            let finished = {
                let mut shared_guard = lock(shared);
                let current = shared_guard.current_attempt == attempt;
                if current {
                    shared_guard.current_attempt = 0;
                    shared_guard.control = None;
                    shared_guard.cancel = None;
                    shared_guard.clear_tokens();
                }
                current && !ctx.is_cancelled()
            };
            let _ = delete_pending_secret(ctx);
            let _ = delete_deploy_checkpoint(&ctx.config_dir, &ctx.library_id);
            if !finished {
                return;
            }
            send_update(sink, update);
            send_finished(
                sink,
                library_gen,
                Ok(DeployFinishedInfo {
                    worker_url: pending.worker_url.clone(),
                    storage: pending.storage.clone(),
                }),
                false,
                false,
            );
        }
        Err(message) => {
            let message = redact(&message, &scrub_list);
            let cached = {
                let mut shared_guard = lock(shared);
                if shared_guard.current_attempt == attempt && !ctx.is_cancelled() {
                    let checkpoint =
                        pending_checkpoint(
                            load_deploy_checkpoint(&ctx.config_dir, &ctx.library_id),
                            pending,
                        );
                    // 持锁更新内存与钥匙串/检查点，防止与取消/切库清理交错后复写残留密钥。
                    let _ = save_deploy_checkpoint(&ctx.config_dir, &ctx.library_id, &checkpoint);
                    let _ = save_pending_secret(ctx, pending);
                    shared_guard.current_attempt = 0;
                    shared_guard.control = None;
                    shared_guard.cancel = None;
                    shared_guard.api_token = None;
                    shared_guard.setup_token = None;
                    shared_guard.pending = Some(pending.clone());
                    shared_guard.checkpoint = Some(checkpoint);
                    true
                } else {
                    false
                }
            };
            if !cached {
                return;
            }
            send_finished(sink, library_gen, Err(message), true, true);
        }
    }
}

/// 核心部署失败/暂停/取消收尾（与保存事务失败区分：不保留待保存密钥）。
pub(super) fn handle_deploy_failure(
    ctx: CloudSyncContext,
    target: CloudLibraryTarget,
    attempt: u64,
    failure: DeployFailure,
    secrets: &[&str],
    sink: &CloudMsgSink,
    shared: &Arc<Mutex<DeployShared>>,
    cancelled: bool,
) {
    let library_gen = target.library_gen;
    let kind = failure.error.kind.clone();
    if cancelled || matches!(kind, DeployErrorKind::Cancelled) {
        let pair = {
            let mut shared_guard = lock(shared);
            if shared_guard.current_attempt == attempt {
                let pair = shared_guard.cancel_active();
                shared_guard.clear_tokens();
                Some(pair)
            } else {
                None
            }
        };
        if let Some((control, cancel)) = pair {
            if let Some(control) = control {
                control.request_cancel();
            }
            if let Some(cancel) = cancel {
                cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        return;
    }
    if matches!(kind, DeployErrorKind::Paused) {
        // 暂停：先确认仍是当前尝试，再落盘检查点，最后回收槽位并保留内存 SETUP_TOKEN。
        if lock(shared).current_attempt != attempt {
            return;
        }
        let _ = save_deploy_checkpoint(&ctx.config_dir, &ctx.library_id, &failure.checkpoint);
        let still_current = {
            let mut shared_guard = lock(shared);
            if shared_guard.current_attempt == attempt {
                shared_guard.current_attempt = 0;
                shared_guard.control = None;
                shared_guard.cancel = None;
                shared_guard.checkpoint = Some(failure.checkpoint.clone());
                true
            } else {
                false
            }
        };
        if !still_current {
            return;
        }
        (sink)(Msg::CloudSync(CloudSyncMsg::CloudSyncDeployPaused {
            library_gen,
        }));
        return;
    }
    if lock(shared).current_attempt != attempt {
        return;
    }
    let message = redact(&deploy_error_message(&failure.error), secrets);
    let has_progress = checkpoint_has_progress(&failure.checkpoint);
    let has_checkpoint = if has_progress {
        save_deploy_checkpoint(&ctx.config_dir, &ctx.library_id, &failure.checkpoint).is_ok()
            || load_deploy_checkpoint(&ctx.config_dir, &ctx.library_id).is_some()
    } else {
        load_deploy_checkpoint(&ctx.config_dir, &ctx.library_id).is_some()
    };
    let current = {
        let mut shared_guard = lock(shared);
        if shared_guard.current_attempt == attempt {
            shared_guard.current_attempt = 0;
            shared_guard.control = None;
            shared_guard.cancel = None;
            shared_guard.clear_tokens();
            true
        } else {
            false
        }
    };
    if !current {
        return;
    }
    send_finished(sink, library_gen, Err(message), has_checkpoint, false);
}

/// 取消/切库清理：删除待保存密钥临时条目与库外检查点（不触碰已有连接与凭据）。
pub(super) fn cleanup_pending_artifacts(ctx: &CloudSyncContext) {
    let _ = delete_pending_secret(ctx);
    let _ = delete_deploy_checkpoint(&ctx.config_dir, &ctx.library_id);
}

/// 读取共享内存中同目标的待保存结果。
pub(super) fn shared_pending(
    shared: &Arc<Mutex<DeployShared>>,
    target: &CloudLibraryTarget,
) -> Option<PendingSave> {
    let shared_guard = lock(shared);
    if shared_guard.identity_matches(target) {
        shared_guard.pending.clone()
    } else {
        None
    }
}

/// 读取共享内存中同目标的检查点。
pub(super) fn shared_checkpoint(
    shared: &Arc<Mutex<DeployShared>>,
    target: &CloudLibraryTarget,
) -> Option<DeployCheckpoint> {
    let shared_guard = lock(shared);
    if shared_guard.identity_matches(target) {
        shared_guard.checkpoint.clone()
    } else {
        None
    }
}
