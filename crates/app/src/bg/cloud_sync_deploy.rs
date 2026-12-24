//! 云同步一键自部署后台执行（M4b2b-app）。
//!
//! - 部署在独立线程运行：不阻塞普通同步 lane，暂停/取消/续跑由独立控制对象驱动；
//! - 检查点仅含公开资源标识（非密），原子落盘到 `<config_dir>/sync/deploy-checkpoint.json`；
//! - API Token、SETUP_TOKEN 与连接密钥只在内存/系统凭据存储流转，绝不进入检查点、
//!   连接配置、日志、错误文案或 `Debug`；暂停保留 SETUP_TOKEN，成功/失败/取消/切库/
//!   退出清理内存令牌；
//! - 成功后复用 [`save_connection_and_sync`] 事务保存连接并触发首次同步，随后清除
//!   检查点并回发 [`CloudSyncMsg::CloudSyncDeployFinished`] 供界面切到运行态。

#![cfg(not(target_family = "wasm"))]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fullfold_core::sync::{
    cloudflare_deploy_resumable, generate_setup_token, CloudflareDeployConfig, DeployCheckpoint,
    DeployControl, DeployErrorKind, DeployFailure, DeployOptions, DeployOutcome, DeployProgress,
    CLOUDFLARE_API_BASE,
};

use super::cloud_sync::{
    save_connection_and_sync, CloudContextFactory, CloudMsgSink, CloudSyncContext,
    DEPLOY_INVALID_TOKEN_MESSAGE,
};
pub use super::cloud_sync_deploy_checkpoint::{
    checkpoint_has_progress, delete_deploy_checkpoint, deploy_checkpoint_path,
    deploy_error_message, load_deploy_checkpoint, save_deploy_checkpoint,
};
use super::cloud_sync_deploy_checkpoint::redact;
use super::cloud_sync_msgs::{CloudSyncJob, CloudSyncMsg, DeployFinishedInfo};
use super::Msg;
use crate::state::cloud_sync::{
    cloud_now_ms, CloudConnectionConfig, CloudLibraryTarget, CloudSecret, CloudSyncUpdate,
};

/// 同一步内进度消息最小间隔（毫秒；步骤切换始终放行）。
const PROGRESS_MIN_INTERVAL_MS: u64 = 200;

// ---------------------------------------------------------------- 共享会话与线程

fn lock(shared: &Mutex<DeployShared>) -> MutexGuard<'_, DeployShared> {
    shared.lock().unwrap_or_else(|poison| poison.into_inner())
}

struct DeployShared {
    next_attempt: u64,
    current_attempt: u64,
    library_gen: u64,
    library_id: String,
    control: Option<Arc<DeployControl>>,
    cancel: Option<Arc<AtomicBool>>,
    api_token: Option<String>,
    setup_token: Option<String>,
    checkpoint: Option<DeployCheckpoint>,
}

impl DeployShared {
    fn new() -> Self {
        Self {
            next_attempt: 0,
            current_attempt: 0,
            library_gen: 0,
            library_id: String::new(),
            control: None,
            cancel: None,
            api_token: None,
            setup_token: None,
            checkpoint: None,
        }
    }

    fn identity_matches(&self, target: &CloudLibraryTarget) -> bool {
        self.library_gen != 0
            && self.library_gen == target.library_gen
            && self.library_id == target.library_id
    }

    fn clear_tokens(&mut self) {
        self.api_token = None;
        self.setup_token = None;
        self.checkpoint = None;
    }

    fn clear_session(&mut self) {
        self.clear_tokens();
        self.library_gen = 0;
        self.library_id.clear();
    }

    fn cancel_active(&mut self) -> (Option<Arc<DeployControl>>, Option<Arc<AtomicBool>>) {
        self.current_attempt = 0;
        (self.control.take(), self.cancel.take())
    }
}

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

/// 部署运行时：独立于同步 lane 的部署线程、暂停/取消控制与内存令牌会话。
pub struct DeployRuntime {
    shared: Arc<Mutex<DeployShared>>,
    threads: Vec<DeployThread>,
}

impl Default for DeployRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl DeployRuntime {
    /// 构造空部署运行时。
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Mutex::new(DeployShared::new())),
            threads: Vec::new(),
        }
    }

    /// 普通同步任务切换图库代次/目标时取消旧部署并清理内存令牌（不触碰库外检查点）。
    pub fn on_sync_target(&mut self, target: &CloudLibraryTarget) {
        self.on_job_target(target);
        self.reap();
    }

    /// 处理部署专属任务（由 [`super::cloud_sync_runtime::CloudScheduler`] 转发）。
    pub fn handle(
        &mut self,
        job: CloudSyncJob,
        factory: &CloudContextFactory,
        sink: &CloudMsgSink,
    ) {
        self.reap();
        let target = job.target().clone();
        self.on_job_target(&target);
        match job {
            CloudSyncJob::CloudSyncDeployLoad { target } => {
                let checkpoint = match factory(target.clone()) {
                    Ok(ctx) => load_deploy_checkpoint(&ctx.config_dir),
                    Err(_) => None,
                };
                (sink)(Msg::CloudSync(CloudSyncMsg::CloudSyncDeployCheckpoint {
                    library_gen: target.library_gen,
                    checkpoint,
                }));
            }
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
            CloudSyncJob::CloudSyncDeployCancel { target } => {
                let pair = {
                    let mut shared = lock(&self.shared);
                    if shared.identity_matches(&target) {
                        let pair = shared.cancel_active();
                        shared.clear_tokens();
                        pair
                    } else {
                        (None, None)
                    }
                };
                cancel_pair(pair.0, pair.1);
            }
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
                    factory,
                    sink,
                );
            }
            CloudSyncJob::CloudSyncDeployResume {
                target,
                token,
                api_base_override,
            } => {
                self.resume_attempt(target, token, api_base_override, factory, sink);
            }
            _ => {}
        }
    }

    /// 取消全部部署并清理内存令牌；有界等待线程退出（超时分离，线程已无法再发消息/写盘）。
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

    fn on_job_target(&mut self, target: &CloudLibraryTarget) {
        let pair = {
            let mut shared = lock(&self.shared);
            if shared.library_gen == 0
                || (shared.library_gen == target.library_gen
                    && shared.library_id == target.library_id)
            {
                None
            } else {
                let pair = shared.cancel_active();
                shared.clear_session();
                Some(pair)
            }
        };
        if let Some((control, cancel)) = pair {
            cancel_pair(control, cancel);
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

    #[allow(clippy::too_many_arguments)]
    fn start_attempt(
        &mut self,
        target: CloudLibraryTarget,
        token: String,
        api_base_override: Option<String>,
        previous_checkpoint: Option<DeployCheckpoint>,
        factory: &CloudContextFactory,
        sink: &CloudMsgSink,
    ) {
        let token = token.trim().to_string();
        if token.is_empty() {
            let has_checkpoint = factory(target.clone())
                .ok()
                .is_some_and(|ctx| load_deploy_checkpoint(&ctx.config_dir).is_some());
            send_finished(
                sink,
                target.library_gen,
                Err(DEPLOY_INVALID_TOKEN_MESSAGE.to_string()),
                has_checkpoint,
            );
            return;
        }
        let mut ctx = match factory(target.clone()) {
            Ok(ctx) => ctx,
            Err(message) => {
                send_finished(sink, target.library_gen, Err(message), false);
                return;
            }
        };
        let previous = previous_checkpoint.or_else(|| load_deploy_checkpoint(&ctx.config_dir));
        let setup_token = generate_setup_token();
        let cancel = Arc::new(AtomicBool::new(false));
        let control = Arc::new(DeployControl::new());
        ctx = ctx.with_cancel(cancel.clone());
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
            shared.api_token = Some(token.clone());
            shared.setup_token = Some(setup_token.clone());
            shared.checkpoint = previous.clone();
            shared.control = Some(control.clone());
            shared.cancel = Some(cancel.clone());
            attempt
        };
        self.spawn_thread(
            ctx,
            target,
            attempt,
            token,
            setup_token,
            previous,
            api_base_override,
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
        factory: &CloudContextFactory,
        sink: &CloudMsgSink,
    ) {
        let mut ctx = match factory(target.clone()) {
            Ok(ctx) => ctx,
            Err(message) => {
                let has_checkpoint = false;
                send_finished(sink, target.library_gen, Err(message), has_checkpoint);
                return;
            }
        };
        let disk_checkpoint = load_deploy_checkpoint(&ctx.config_dir);
        let (running, token_resolved, setup_resolved, previous_resolved) = {
            let shared = lock(&self.shared);
            let same = shared.identity_matches(&target);
            if same && shared.current_attempt != 0 {
                (true, None, None, None)
            } else {
                let token = token
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
                    .or_else(|| if same { shared.api_token.clone() } else { None });
                (false, token, if same { shared.setup_token.clone() } else { None }, if same {
                    shared.checkpoint.clone()
                } else {
                    None
                })
            }
        };
        if running {
            return;
        }
        let Some(token) = token_resolved else {
            let has_checkpoint = previous_resolved.is_some() || disk_checkpoint.is_some();
            send_finished(
                sink,
                target.library_gen,
                Err(DEPLOY_INVALID_TOKEN_MESSAGE.to_string()),
                has_checkpoint,
            );
            return;
        };
        let setup_token = setup_resolved.unwrap_or_else(generate_setup_token);
        let previous = previous_resolved.or(disk_checkpoint);
        let cancel = Arc::new(AtomicBool::new(false));
        let control = Arc::new(DeployControl::new());
        ctx = ctx.with_cancel(cancel.clone());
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
            shared.api_token = Some(token.clone());
            shared.setup_token = Some(setup_token.clone());
            shared.checkpoint = previous.clone();
            shared.control = Some(control.clone());
            shared.cancel = Some(cancel.clone());
            attempt
        };
        self.spawn_thread(
            ctx,
            target,
            attempt,
            token,
            setup_token,
            previous,
            api_base_override,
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
        token: String,
        setup_token: String,
        previous: Option<DeployCheckpoint>,
        api_base_override: Option<String>,
        control: Arc<DeployControl>,
        cancel: Arc<AtomicBool>,
        sink: &CloudMsgSink,
    ) {
        let shared = self.shared.clone();
        let thread_sink = sink.clone();
        let library_gen = target.library_gen;
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let spawned = std::thread::Builder::new()
            .name(format!("fullfold-cloud-deploy-{library_gen}"))
            .spawn(move || {
                run_deploy(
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
                );
                let _ = done_tx.send(());
            });
        match spawned {
            Ok(handle) => self.threads.push(DeployThread {
                done: done_rx,
                handle: Some(handle),
            }),
            Err(_) => {
                let mut shared = lock(&self.shared);
                if shared.current_attempt == attempt {
                    shared.current_attempt = 0;
                    shared.control = None;
                    shared.cancel = None;
                    shared.clear_tokens();
                }
                drop(shared);
                send_finished(
                    sink,
                    library_gen,
                    Err("无法启动部署线程，请重试。".to_string()),
                    false,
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

fn send_finished(
    sink: &CloudMsgSink,
    library_gen: u64,
    result: Result<DeployFinishedInfo, String>,
    has_checkpoint: bool,
) {
    (sink)(Msg::CloudSync(CloudSyncMsg::CloudSyncDeployFinished {
        library_gen,
        result,
        has_checkpoint,
    }));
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
                handle_success(
                    ctx, target, attempt, outcome, &secrets, &sink, &shared, cancelled,
                );
            }
            Err(failure) => {
                handle_failure(
                    ctx, target, attempt, failure, &secrets, &sink, &shared, cancelled,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_success(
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
    let still_current = {
        let shared_guard = lock(shared);
        shared_guard.current_attempt == attempt && !cancelled
    };
    if !still_current {
        let mut shared_guard = lock(shared);
        if shared_guard.current_attempt == attempt {
            shared_guard.current_attempt = 0;
            shared_guard.control = None;
            shared_guard.cancel = None;
            shared_guard.clear_tokens();
        }
        return;
    }
    let DeployOutcome {
        worker_url,
        connection_key,
        storage,
        ..
    } = outcome;
    let sync_videos = ctx
        .paths()
        .load_state()
        .map(|state| state.sync_videos)
        .unwrap_or(false);
    let config = CloudConnectionConfig::new_self_hosted("自部署", worker_url.clone()).normalized();
    let secret = CloudSecret::self_hosted(connection_key.clone());
    let mut scrub_list = secrets.to_vec();
    scrub_list.push(connection_key.as_str());
    let saved = save_connection_and_sync(&ctx, &config, &secret, sync_videos, cloud_now_ms());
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
            let _ = delete_deploy_checkpoint(&ctx.config_dir);
            if !finished {
                return;
            }
            send_update(sink, update);
            send_finished(
                sink,
                library_gen,
                Ok(DeployFinishedInfo {
                    worker_url,
                    storage,
                }),
                false,
            );
        }
        Err(message) => {
            let message = redact(&message, &scrub_list);
            let finished = {
                let mut shared_guard = lock(shared);
                let current = shared_guard.current_attempt == attempt;
                if current {
                    shared_guard.current_attempt = 0;
                    shared_guard.control = None;
                    shared_guard.cancel = None;
                    shared_guard.clear_tokens();
                }
                current
            };
            let _ = delete_deploy_checkpoint(&ctx.config_dir);
            if !finished {
                return;
            }
            send_finished(sink, library_gen, Err(message), false);
        }
    }
}

fn handle_failure(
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
            cancel_pair(control, cancel);
        }
        return;
    }
    if matches!(kind, DeployErrorKind::Paused) {
        // 暂停：先确认仍是当前尝试，再落盘检查点，最后回收槽位并保留内存 SETUP_TOKEN。
        if lock(shared).current_attempt != attempt {
            return;
        }
        let _ = save_deploy_checkpoint(&ctx.config_dir, &failure.checkpoint);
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
        save_deploy_checkpoint(&ctx.config_dir, &failure.checkpoint).is_ok()
            || load_deploy_checkpoint(&ctx.config_dir).is_some()
    } else {
        load_deploy_checkpoint(&ctx.config_dir).is_some()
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
    send_finished(sink, library_gen, Err(message), has_checkpoint);
}

fn send_update(sink: &CloudMsgSink, update: CloudSyncUpdate) {
    (sink)(Msg::CloudSync(CloudSyncMsg::CloudSyncSnapshot(update)));
}
