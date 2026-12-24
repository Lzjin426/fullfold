//! 云同步一键自部署后台执行（M4b2b-app）。
//!
//! - 部署在独立线程运行：不阻塞普通同步 lane，暂停/取消/续跑由独立控制对象驱动；
//! - 检查点仅含公开资源标识（非密），原子落盘到 `<config_dir>/sync/deploy-checkpoint.json`；
//! - API Token、SETUP_TOKEN 与连接密钥只在内存/系统凭据存储流转，绝不进入检查点、
//!   连接配置、日志、错误文案或 `Debug`；暂停保留 SETUP_TOKEN，成功/失败/取消/切库/
//!   退出清理内存令牌；
//! - 核心部署成功但连接保存失败时，待保存结果（`worker_url`/`connection_key`）留在
//!   同库代次共享状态与系统钥匙串临时条目，检查点不删除；重试/重启续跑仅重跑保存事务，
//!   不再请求 Cloudflare，避免已初始化后的 409 死路。

#![cfg(not(target_family = "wasm"))]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fullfold_core::sync::{
    cloudflare_deploy_resumable, generate_setup_token, CloudflareDeployConfig, DeployCheckpoint,
    DeployControl, DeployOptions, DeployProgress, CLOUDFLARE_API_BASE,
};

use super::cloud_sync::{
    CloudContextFactory, CloudMsgSink, CloudSyncContext, DEPLOY_INVALID_TOKEN_MESSAGE,
};
pub use super::cloud_sync_deploy_checkpoint::{
    checkpoint_has_progress, delete_deploy_checkpoint, deploy_checkpoint_path,
    deploy_error_message, load_deploy_checkpoint, save_deploy_checkpoint,
};
use super::cloud_sync_deploy_checkpoint::redact;
use super::cloud_sync_deploy_finish::{
    already_initialized_message, cleanup_pending_artifacts, complete_pending_save,
    handle_deploy_failure, handle_deploy_success, pending_checkpoint, send_finished, shared_checkpoint,
    shared_pending,
};
use super::cloud_sync_deploy_state::{
    load_pending_secret, lock, save_pending_secret, DeployShared, PendingSave,
};
use super::cloud_sync_msgs::{CloudSyncJob, CloudSyncMsg};
use super::Msg;
use crate::state::cloud_sync::{cloud_now_ms, CloudLibraryTarget};

/// 同一步内进度消息最小间隔（毫秒；步骤切换始终放行）。
const PROGRESS_MIN_INTERVAL_MS: u64 = 200;

// ---------------------------------------------------------------- 共享会话与线程

fn cancel_pair(control: Option<Arc<DeployControl>>, cancel: Option<Arc<AtomicBool>>) {
    if let Some(control) = control {
        control.request_cancel();
    }
    if let Some(cancel) = cancel {
        cancel.store(true, Ordering::SeqCst);
    }
}

struct DeployThread {
    done: mpsc::Receiver<()>,
    handle: Option<JoinHandle<()>>,
}

enum DeployWork {
    Core {
        token: String,
        setup_token: String,
        previous: Option<DeployCheckpoint>,
        api_base_override: Option<String>,
    },
    Pending(PendingSave),
}

/// 部署运行时：独立于同步 lane 的部署线程、暂停/取消控制与内存令牌会话。
pub struct DeployRuntime {
    shared: Arc<Mutex<DeployShared>>,
    threads: Vec<DeployThread>,
    factory: CloudContextFactory,
}

impl DeployRuntime {
    /// 构造空部署运行时（保留上下文构造器用于取消/切库/重启清理待保存项）。
    pub fn new(factory: CloudContextFactory) -> Self {
        Self {
            shared: Arc::new(Mutex::new(DeployShared::new())),
            threads: Vec::new(),
            factory,
        }
    }

    /// 普通同步任务切换图库代次/目标时取消旧部署并清理旧库待保存项与检查点。
    pub fn on_sync_target(&mut self, target: &CloudLibraryTarget) {
        self.on_job_target(target);
        self.reap();
    }

    /// 处理部署专属任务（由 [`super::cloud_sync_runtime::CloudScheduler`] 转发）。
    pub fn handle(&mut self, job: CloudSyncJob, sink: &CloudMsgSink) {
        self.reap();
        let target = job.target().clone();
        self.on_job_target(&target);
        match job {
            CloudSyncJob::CloudSyncDeployLoad { target } => self.load_checkpoint(target, sink),
            CloudSyncJob::CloudSyncDeployPause { target } => {
                let control = {
                    let shared = lock(&self.shared);
                    if shared.identity_matches(&target) && shared.current_attempt != 0 {
                        shared.control.clone()
                    } else {
                        None
                    }
                };
                if let Some(control) = control {
                    control.request_pause();
                }
            }
            CloudSyncJob::CloudSyncDeployCancel { target } => self.cancel(&target),
            CloudSyncJob::CloudSyncDeployClearToken { target } => {
                let mut shared = lock(&self.shared);
                if shared.identity_matches(&target) {
                    shared.api_token = None;
                }
            }
            CloudSyncJob::CloudSyncDeployStart {
                target,
                token,
                api_base_override,
                previous_checkpoint,
            } => {
                self.start_attempt(
                    target,
                    token,
                    api_base_override,
                    previous_checkpoint,
                    sink,
                );
            }
            CloudSyncJob::CloudSyncDeployResume {
                target,
                token,
                api_base_override,
            } => {
                self.resume_attempt(target, token, api_base_override, sink);
            }
            _ => {}
        }
    }

    /// 正常退出时清理待保存密钥临时条目与检查点（异常终止后直接重启仍可从钥匙串续跑保存）。
    pub fn cleanup_on_exit(&mut self, target: &CloudLibraryTarget) {
        if let Ok(ctx) = (self.factory)(target.clone()) {
            cleanup_pending_artifacts(&ctx);
        }
    }

    /// 取消全部部署并清理内存令牌；有界等待线程退出（磁盘/钥匙串待保存项保留供重启续跑）。
    pub fn shutdown(&mut self, wait: Duration) {
        let pair = {
            let mut shared = lock(&self.shared);
            let pair = shared.cancel_active();
            shared.clear_session();
            pair
        };
        cancel_pair(pair.0, pair.1);
        let deadline = Instant::now() + wait;
        for mut thread in self.threads.drain(..) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let done = if remaining.is_zero() {
                false
            } else {
                matches!(
                    thread.done.recv_timeout(remaining),
                    Ok(()) | Err(RecvTimeoutError::Disconnected)
                )
            };
            if done {
                if let Some(handle) = thread.handle.take() {
                    let _ = handle.join();
                }
            }
        }
    }

    fn load_checkpoint(&mut self, target: CloudLibraryTarget, sink: &CloudMsgSink) {
        let (checkpoint, pending_save) = match (self.factory)(target.clone()) {
            Ok(ctx) => {
                let mem_checkpoint = shared_checkpoint(&self.shared, &target);
                let mem_pending = shared_pending(&self.shared, &target);
                let pending = mem_pending.or_else(|| load_pending_secret(&ctx));
                let checkpoint = load_deploy_checkpoint(&ctx.config_dir)
                    .or(mem_checkpoint)
                    .or_else(|| pending.as_ref().map(|p| pending_checkpoint(None, p)));
                {
                    let mut shared = lock(&self.shared);
                    if shared.current_attempt == 0
                        && (shared.library_gen == 0 || shared.identity_matches(&target))
                    {
                        shared.library_gen = target.library_gen;
                        shared.library_id = target.library_id.clone();
                        shared.target = Some(target.clone());
                        shared.checkpoint = checkpoint.clone();
                        shared.pending = pending.clone();
                    }
                }
                (checkpoint, pending.is_some())
            }
            Err(_) => (None, false),
        };
        (sink)(Msg::CloudSync(CloudSyncMsg::CloudSyncDeployCheckpoint {
            library_gen: target.library_gen,
            checkpoint,
            pending_save,
        }));
    }

    fn cancel(&mut self, target: &CloudLibraryTarget) {
        let (pair, cleanup) = {
            let mut shared = lock(&self.shared);
            if shared.identity_matches(target) {
                let pair = shared.cancel_active();
                shared.clear_tokens();
                (pair, true)
            } else if shared.library_gen == 0 {
                ((None, None), true)
            } else {
                ((None, None), false)
            }
        };
        cancel_pair(pair.0, pair.1);
        if cleanup {
            if let Ok(ctx) = (self.factory)(target.clone()) {
                cleanup_pending_artifacts(&ctx);
            }
        }
    }

    fn resolve_pending(&self, ctx: &CloudSyncContext, target: &CloudLibraryTarget) -> Option<PendingSave> {
        shared_pending(&self.shared, target).or_else(|| load_pending_secret(ctx))
    }

    fn on_job_target(&mut self, target: &CloudLibraryTarget) {
        let (pair, old_target) = {
            let mut shared = lock(&self.shared);
            if shared.library_gen == 0
                || (shared.library_gen == target.library_gen
                    && shared.library_id == target.library_id)
            {
                (None, None)
            } else {
                let pair = shared.cancel_active();
                let old_target = shared.target.clone().or_else(|| shared.take_target_for_cleanup());
                shared.clear_session();
                (Some(pair), old_target)
            }
        };
        if let Some((control, cancel)) = pair {
            cancel_pair(control, cancel);
        }
        if let Some(old_target) = old_target {
            if let Ok(ctx) = (self.factory)(old_target) {
                cleanup_pending_artifacts(&ctx);
            }
        }
    }

    fn reap(&mut self) {
        let mut keep = Vec::new();
        for mut thread in self.threads.drain(..) {
            match thread.done.try_recv() {
                Ok(()) | Err(TryRecvError::Disconnected) => {
                    if let Some(handle) = thread.handle.take() {
                        let _ = handle.join();
                    }
                }
                Err(TryRecvError::Empty) => keep.push(thread),
            }
        }
        self.threads = keep;
    }

    fn begin_pending_save(
        &mut self,
        ctx: CloudSyncContext,
        target: CloudLibraryTarget,
        pending: PendingSave,
        sink: &CloudMsgSink,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        let control = Arc::new(DeployControl::new());
        let ctx = ctx.with_cancel(cancel.clone());
        let old = {
            let mut shared = lock(&self.shared);
            shared.cancel_active()
        };
        cancel_pair(old.0, old.1);
        let attempt = {
            let mut shared = lock(&self.shared);
            shared.next_attempt = shared.next_attempt.wrapping_add(1).max(1);
            let attempt = shared.next_attempt;
            let existing = load_deploy_checkpoint(&ctx.config_dir).or_else(|| {
                if shared.identity_matches(&target) {
                    shared.checkpoint.clone()
                } else {
                    None
                }
            });
            let checkpoint = pending_checkpoint(existing, &pending);
            shared.current_attempt = attempt;
            shared.library_gen = target.library_gen;
            shared.library_id = target.library_id.clone();
            shared.target = Some(target.clone());
            shared.api_token = None;
            shared.setup_token = None;
            shared.checkpoint = Some(checkpoint.clone());
            shared.pending = Some(pending.clone());
            shared.control = Some(control.clone());
            shared.cancel = Some(cancel.clone());
            let _ = save_deploy_checkpoint(&ctx.config_dir, &checkpoint);
            let _ = save_pending_secret(&ctx, &pending);
            attempt
        };
        self.spawn_thread(
            ctx,
            target,
            attempt,
            DeployWork::Pending(pending),
            control,
            cancel,
            sink,
        );
    }

    fn start_attempt(
        &mut self,
        target: CloudLibraryTarget,
        token: String,
        api_base_override: Option<String>,
        previous_checkpoint: Option<DeployCheckpoint>,
        sink: &CloudMsgSink,
    ) {
        let token = token.trim().to_string();
        let ctx = match (self.factory)(target.clone()) {
            Ok(ctx) => ctx,
            Err(message) => {
                send_finished(sink, target.library_gen, Err(message), false, false);
                return;
            }
        };
        if let Some(pending) = self.resolve_pending(&ctx, &target) {
            self.begin_pending_save(ctx, target, pending, sink);
            return;
        }
        let previous = previous_checkpoint.or_else(|| load_deploy_checkpoint(&ctx.config_dir));
        if previous.as_ref().is_some_and(|checkpoint| checkpoint.setup_done) {
            send_finished(
                sink,
                target.library_gen,
                Err(already_initialized_message()),
                true,
                false,
            );
            return;
        }
        if token.is_empty() {
            send_finished(
                sink,
                target.library_gen,
                Err(DEPLOY_INVALID_TOKEN_MESSAGE.to_string()),
                previous.is_some(),
                false,
            );
            return;
        }
        let setup_token = generate_setup_token();
        let cancel = Arc::new(AtomicBool::new(false));
        let control = Arc::new(DeployControl::new());
        let ctx = ctx.with_cancel(cancel.clone());
        let old = {
            let mut shared = lock(&self.shared);
            shared.cancel_active()
        };
        cancel_pair(old.0, old.1);
        let attempt = {
            let mut shared = lock(&self.shared);
            shared.next_attempt = shared.next_attempt.wrapping_add(1).max(1);
            let attempt = shared.next_attempt;
            shared.current_attempt = attempt;
            shared.library_gen = target.library_gen;
            shared.library_id = target.library_id.clone();
            shared.target = Some(target.clone());
            shared.api_token = Some(token.clone());
            shared.setup_token = Some(setup_token.clone());
            shared.checkpoint = previous.clone();
            shared.pending = None;
            shared.control = Some(control.clone());
            shared.cancel = Some(cancel.clone());
            attempt
        };
        self.spawn_thread(
            ctx,
            target,
            attempt,
            DeployWork::Core {
                token,
                setup_token,
                previous,
                api_base_override,
            },
            control,
            cancel,
            sink,
        );
    }

    fn resume_attempt(
        &mut self,
        target: CloudLibraryTarget,
        token: Option<String>,
        api_base_override: Option<String>,
        sink: &CloudMsgSink,
    ) {
        let ctx = match (self.factory)(target.clone()) {
            Ok(ctx) => ctx,
            Err(message) => {
                send_finished(sink, target.library_gen, Err(message), false, false);
                return;
            }
        };
        let running = {
            let shared = lock(&self.shared);
            shared.identity_matches(&target) && shared.current_attempt != 0
        };
        if running {
            return;
        }
        if let Some(pending) = self.resolve_pending(&ctx, &target) {
            self.begin_pending_save(ctx, target, pending, sink);
            return;
        }
        let disk_checkpoint = load_deploy_checkpoint(&ctx.config_dir);
        let (token_resolved, setup_resolved, previous_resolved) = {
            let shared = lock(&self.shared);
            let same = shared.identity_matches(&target);
            let token = token
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .or_else(|| if same { shared.api_token.clone() } else { None });
            (
                token,
                if same { shared.setup_token.clone() } else { None },
                if same { shared.checkpoint.clone() } else { None },
            )
        };
        let previous = previous_resolved.or(disk_checkpoint);
        if previous.as_ref().is_some_and(|checkpoint| checkpoint.setup_done) {
            send_finished(
                sink,
                target.library_gen,
                Err(already_initialized_message()),
                true,
                false,
            );
            return;
        }
        let Some(token) = token_resolved else {
            send_finished(
                sink,
                target.library_gen,
                Err(DEPLOY_INVALID_TOKEN_MESSAGE.to_string()),
                previous.is_some(),
                false,
            );
            return;
        };
        let setup_token = setup_resolved.unwrap_or_else(generate_setup_token);
        let cancel = Arc::new(AtomicBool::new(false));
        let control = Arc::new(DeployControl::new());
        let ctx = ctx.with_cancel(cancel.clone());
        let old = {
            let mut shared = lock(&self.shared);
            shared.cancel_active()
        };
        cancel_pair(old.0, old.1);
        let attempt = {
            let mut shared = lock(&self.shared);
            shared.next_attempt = shared.next_attempt.wrapping_add(1).max(1);
            let attempt = shared.next_attempt;
            shared.current_attempt = attempt;
            shared.library_gen = target.library_gen;
            shared.library_id = target.library_id.clone();
            shared.target = Some(target.clone());
            shared.api_token = Some(token.clone());
            shared.setup_token = Some(setup_token.clone());
            shared.checkpoint = previous.clone();
            shared.pending = None;
            shared.control = Some(control.clone());
            shared.cancel = Some(cancel.clone());
            attempt
        };
        self.spawn_thread(
            ctx,
            target,
            attempt,
            DeployWork::Core {
                token,
                setup_token,
                previous,
                api_base_override,
            },
            control,
            cancel,
            sink,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_thread(
        &mut self,
        ctx: CloudSyncContext,
        target: CloudLibraryTarget,
        attempt: u64,
        work: DeployWork,
        control: Arc<DeployControl>,
        cancel: Arc<AtomicBool>,
        sink: &CloudMsgSink,
    ) {
        let shared = self.shared.clone();
        let thread_sink = sink.clone();
        let library_gen = target.library_gen;
        let pending_mode = matches!(work, DeployWork::Pending(_));
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let spawned = std::thread::Builder::new()
            .name(format!("fullfold-cloud-deploy-{library_gen}"))
            .spawn(move || {
                match work {
                    DeployWork::Core {
                        token,
                        setup_token,
                        previous,
                        api_base_override,
                    } => run_deploy(
                        ctx,
                        target,
                        attempt,
                        token,
                        setup_token,
                        previous,
                        api_base_override,
                        control,
                        cancel,
                        thread_sink,
                        shared,
                    ),
                    DeployWork::Pending(pending) => {
                        let cancelled = control.is_cancelled()
                            || cancel.load(Ordering::SeqCst)
                            || ctx.is_cancelled();
                        complete_pending_save(
                            &ctx,
                            &target,
                            attempt,
                            &pending,
                            &[],
                            &thread_sink,
                            &shared,
                            cancelled,
                        );
                    }
                }
                let _ = done_tx.send(());
            });
        match spawned {
            Ok(handle) => self.threads.push(DeployThread {
                done: done_rx,
                handle: Some(handle),
            }),
            Err(_) => {
                let (has_checkpoint, pending_save) = {
                    let mut shared = lock(&self.shared);
                    if shared.current_attempt == attempt {
                        shared.current_attempt = 0;
                        shared.control = None;
                        shared.cancel = None;
                        if pending_mode {
                            let has_checkpoint =
                                shared.pending.is_some() || shared.checkpoint.is_some();
                            (has_checkpoint, shared.pending.is_some())
                        } else {
                            shared.clear_tokens();
                            (false, false)
                        }
                    } else {
                        (false, false)
                    }
                };
                send_finished(
                    sink,
                    library_gen,
                    Err("无法启动部署线程，请重试。".to_string()),
                    has_checkpoint,
                    pending_save,
                );
            }
        }
    }
}

impl Drop for DeployRuntime {
    fn drop(&mut self) {
        let pair = {
            let mut shared = lock(&self.shared);
            let pair = shared.cancel_active();
            shared.clear_session();
            pair
        };
        cancel_pair(pair.0, pair.1);
    }
}

// ---------------------------------------------------------------- 部署线程

#[allow(clippy::too_many_arguments)]
fn run_deploy(
    ctx: CloudSyncContext,
    target: CloudLibraryTarget,
    attempt: u64,
    token: String,
    setup_token: String,
    previous: Option<DeployCheckpoint>,
    api_base_override: Option<String>,
    control: Arc<DeployControl>,
    cancel: Arc<AtomicBool>,
    sink: CloudMsgSink,
    shared: Arc<Mutex<DeployShared>>,
) {
    let library_gen = target.library_gen;
    let started = Instant::now();
    let config = CloudflareDeployConfig {
        api_base: api_base_override.unwrap_or_else(|| CLOUDFLARE_API_BASE.to_string()),
        api_token: token,
        ..Default::default()
    };
    let options = DeployOptions {
        previous,
        setup_token,
        now_ms: cloud_now_ms(),
    };
    let api_token_scrub = config.api_token.clone();
    let setup_token_scrub = options.setup_token.clone();
    let mut last_step: Option<u8> = None;
    let mut last_detail = String::new();
    let mut last_emit = Instant::now();
    let mut has_emitted = false;
    {
        let sink_progress = sink.clone();
        let shared_progress = shared.clone();
        let api_scrub = api_token_scrub.as_str();
        let setup_scrub = setup_token_scrub.as_str();
        let mut on_progress = |event: DeployProgress| {
            let step = event.step as u8;
            let detail = redact(&event.detail, &[api_scrub, setup_scrub]);
            let now = Instant::now();
            let duplicate = last_step == Some(step) && detail == last_detail;
            let too_soon = has_emitted
                && last_step == Some(step)
                && now.saturating_duration_since(last_emit)
                    < Duration::from_millis(PROGRESS_MIN_INTERVAL_MS);
            if duplicate || too_soon {
                return;
            }
            last_step = Some(step);
            last_detail = detail.clone();
            last_emit = now;
            has_emitted = true;
            if lock(&shared_progress).current_attempt != attempt {
                return;
            }
            (sink_progress)(Msg::CloudSync(CloudSyncMsg::CloudSyncDeployProgress {
                library_gen,
                step,
                detail,
                elapsed_secs: started.elapsed().as_secs_f32(),
                worker_url: event.worker_url,
                storage: event.storage,
            }));
        };
        let result =
            cloudflare_deploy_resumable(&config, &options, control.as_ref(), &mut on_progress);
        drop(on_progress);
        let secrets = [api_token_scrub.as_str(), setup_token_scrub.as_str()];
        let cancelled =
            control.is_cancelled() || cancel.load(Ordering::SeqCst) || ctx.is_cancelled();
        match result {
            Ok(outcome) => {
                handle_deploy_success(
                    ctx, target, attempt, outcome, &secrets, &sink, &shared, cancelled,
                );
            }
            Err(failure) => {
                handle_deploy_failure(
                    ctx, target, attempt, failure, &secrets, &sink, &shared, cancelled,
                );
            }
        }
    }
}
