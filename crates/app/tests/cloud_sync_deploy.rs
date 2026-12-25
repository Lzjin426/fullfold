//! M4b2b-app 一键自部署接入回归：bg 独立部署执行、检查点持久化/重启续跑、
//! 暂停/续跑/取消/切库、连接保存事务与错误人话/脱敏。
//!
//! 全部用例只连 `127.0.0.1` 临时端口的 Cloudflare 控制面 stub 与 Worker 数据面 stub，
//! 使用临时图库/配置目录与内存凭据存储；不触碰真实 Cloudflare、真实 `%APPDATA%/fullfold*`
//! 或系统钥匙串。

#![cfg(not(target_family = "wasm"))]

#[path = "support/deploy_stub.rs"]
mod deploy_stub;
#[path = "support/selfhost_stub.rs"]
mod selfhost_stub;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use deploy_stub::{R2Mode, Stub as CfStub, StubConfig as CfConfig};
use selfhost_stub::{Stub as WorkerStub, StubConfig as WorkerConfig};

use fullfold_app::bg::cloud_sync::{
    connection_path, default_remote_factory, delete_deploy_checkpoint, deploy_checkpoint_path,
    load_connection, load_deploy_checkpoint, read_persisted_failure, save_connection,
    save_deploy_checkpoint, secret_account_for, pending_secret_account_for, CloudContextFactory,
    CloudLibraryTarget, CloudMsgSink, CloudScheduler, CloudSecret, CloudSyncContext,
    CloudSyncOutcomeKind, CloudSyncState, CloudSyncStatus, CloudSyncTrigger,
    CloudConnectionConfig, DEPLOY_ALREADY_INITIALIZED_MESSAGE, DEPLOY_INTERRUPTED_MESSAGE,
    DEPLOY_INVALID_TOKEN_MESSAGE,
};
use fullfold_app::bg::cloud_sync_msgs::{CloudSyncJob, CloudSyncMsg, DeployFinishedInfo};
use fullfold_app::bg::Msg;
use fullfold_app::platform::secrets::{InMemorySecretStore, SecretStore};
use fullfold_core::config::edition::Edition;
use fullfold_core::sync::{
    DeployCheckpoint, LibrarySyncState, SyncPaths, DEFAULT_D1_NAME, DEFAULT_R2_BUCKET_NAME,
    DEFAULT_WORKER_NAME,
};
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold,
};

const API_TOKEN: &str = "cf-token-example-not-real-0123456789abcdef";
const WRONG_API_TOKEN: &str = "cf-wrong-token-example-0000";
const BASE_TEXT: &str = "P1\n\nP2\n\nP3\n\nP4\n";
const WAIT: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------- 辅助

struct SinkBuf {
    msgs: Mutex<Vec<Msg>>,
    cv: Condvar,
}

impl Default for SinkBuf {
    fn default() -> Self {
        Self {
            msgs: Mutex::new(Vec::new()),
            cv: Condvar::new(),
        }
    }
}

impl SinkBuf {
    fn push(&self, msg: Msg) {
        self.msgs.lock().unwrap().push(msg);
        self.cv.notify_all();
    }

    fn wait_remove<F: Fn(&Msg) -> bool>(&self, pred: F, timeout: Duration) -> Option<Msg> {
        let mut msgs = self.msgs.lock().unwrap();
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(index) = msgs.iter().position(&pred) {
                return Some(msgs.remove(index));
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            let (guard, _) = self.cv.wait_timeout(msgs, remaining).unwrap();
            msgs = guard;
        }
    }

    fn take_all(&self) -> Vec<Msg> {
        std::mem::take(&mut *self.msgs.lock().unwrap())
    }

    fn has_any<F: Fn(&Msg) -> bool>(&self, pred: F) -> bool {
        self.msgs.lock().unwrap().iter().any(pred)
    }
}

fn start_scheduler(
    config_dir: PathBuf,
    store: Arc<dyn SecretStore>,
) -> (CloudScheduler, Arc<SinkBuf>) {
    let factory: CloudContextFactory = Arc::new(move |target| {
        Ok(CloudSyncContext::new(
            target.root.clone(),
            config_dir.clone(),
            target.library_id.clone(),
            target.library_gen,
            Edition::Dev,
            "测试设备",
            store.clone(),
            default_remote_factory(),
        ))
    });
    let buf = Arc::new(SinkBuf::default());
    let sink_buf = buf.clone();
    let sink: CloudMsgSink = Arc::new(move |msg| sink_buf.push(msg));
    let scheduler =
        CloudScheduler::new(factory, sink).with_shutdown_wait(Duration::from_millis(400));
    (scheduler, buf)
}

fn target(root: &Path, library_id: &str, generation: u64) -> CloudLibraryTarget {
    CloudLibraryTarget {
        library_gen: generation,
        root: root.to_path_buf(),
        library_id: library_id.to_string(),
    }
}

fn worker_stub() -> WorkerStub {
    let mut config = WorkerConfig::default();
    config.initialized = false;
    config.accept_any_setup_token = true;
    config.storage = "r2".to_string();
    WorkerStub::start(config)
}

fn cf_stub(worker_base: &str, r2_mode: R2Mode) -> CfStub {
    let mut config = CfConfig::default();
    config.worker_base_url = Some(worker_base.to_string());
    config.r2_mode = r2_mode;
    CfStub::start(config)
}

fn capture_article(backend: &Fullfold, title: &str, markdown: &str) -> String {
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: format!("https://example.com/{title}"),
            title: title.to_string(),
            site: "example.com".to_string(),
            author: Some("alice".to_string()),
            published_at: Some("2026-12-01".to_string()),
            excerpt: Some("摘要".to_string()),
        },
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html: format!("<html><body><h1>{title}</h1><p>正文</p></body></html>"),
            text: String::new(),
            reading_min: 0,
            template: None,
            chat: None,
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).expect("捕获文章");
    assert!(report.failed.is_empty(), "捕获失败");
    report.items[0].clone()
}

fn wait_finished(
    buf: &SinkBuf,
    library_gen: u64,
) -> (Result<DeployFinishedInfo, String>, bool, bool) {
    let msg = buf
        .wait_remove(
            |msg| {
                matches!(
                    msg,
                    Msg::CloudSync(CloudSyncMsg::CloudSyncDeployFinished { library_gen: generation, .. })
                        if *generation == library_gen
                )
            },
            WAIT,
        )
        .expect("等待部署完成回包");
    match msg {
        Msg::CloudSync(CloudSyncMsg::CloudSyncDeployFinished {
            result,
            has_checkpoint,
            pending_save,
            ..
        }) => (result, has_checkpoint, pending_save),
        _ => unreachable!(),
    }
}

fn wait_checkpoint(
    buf: &SinkBuf,
    library_gen: u64,
) -> (Option<DeployCheckpoint>, bool) {
    let msg = buf
        .wait_remove(
            |msg| {
                matches!(
                    msg,
                    Msg::CloudSync(CloudSyncMsg::CloudSyncDeployCheckpoint { library_gen: generation, .. })
                        if *generation == library_gen
                )
            },
            WAIT,
        )
        .expect("等待部署检查点回包");
    match msg {
        Msg::CloudSync(CloudSyncMsg::CloudSyncDeployCheckpoint {
            checkpoint,
            pending_save,
            ..
        }) => (checkpoint, pending_save),
        _ => unreachable!(),
    }
}

fn wait_paused(buf: &SinkBuf, library_gen: u64) -> bool {
    buf.wait_remove(
        |msg| {
            matches!(
                msg,
                Msg::CloudSync(CloudSyncMsg::CloudSyncDeployPaused { library_gen: generation })
                    if *generation == library_gen
            )
        },
        WAIT,
    )
    .is_some()
}

fn wait_snapshot(buf: &SinkBuf, library_gen: u64) -> fullfold_app::bg::cloud_sync::CloudSyncUpdate {
    let msg = buf
        .wait_remove(
            |msg| {
                matches!(
                    msg,
                    Msg::CloudSync(CloudSyncMsg::CloudSyncSnapshot(update))
                        if update.snapshot.library_gen == library_gen
                )
            },
            WAIT,
        )
        .expect("等待快照回包");
    match msg {
        Msg::CloudSync(CloudSyncMsg::CloudSyncSnapshot(update)) => update,
        _ => unreachable!(),
    }
}

fn wait_capacity(
    buf: &SinkBuf,
    library_gen: u64,
) -> Result<fullfold_core::sync::SyncCapacity, String> {
    let msg = buf
        .wait_remove(
            |msg| {
                matches!(
                    msg,
                    Msg::CloudSync(CloudSyncMsg::CloudSyncCapacity { library_gen: generation, .. })
                        if *generation == library_gen
                )
            },
            WAIT,
        )
        .expect("等待容量回包");
    match msg {
        Msg::CloudSync(CloudSyncMsg::CloudSyncCapacity { result, .. }) => result,
        _ => unreachable!(),
    }
}

struct ProgressView {
    step: u8,
    detail: String,
    elapsed_secs: f32,
    worker_url: Option<String>,
    storage: Option<String>,
}

fn collect_msgs(msgs: &[Msg]) -> (Vec<ProgressView>, bool, bool, Vec<fullfold_app::bg::cloud_sync::CloudSyncUpdate>) {
    let mut progress = Vec::new();
    let mut paused = false;
    let mut other_finished = false;
    let mut snapshots = Vec::new();
    for msg in msgs {
        match msg {
            Msg::CloudSync(CloudSyncMsg::CloudSyncDeployProgress {
                step,
                detail,
                elapsed_secs,
                worker_url,
                storage,
                ..
            }) => progress.push(ProgressView {
                step: *step,
                detail: detail.clone(),
                elapsed_secs: *elapsed_secs,
                worker_url: worker_url.clone(),
                storage: storage.clone(),
            }),
            Msg::CloudSync(CloudSyncMsg::CloudSyncDeployPaused { .. }) => paused = true,
            Msg::CloudSync(CloudSyncMsg::CloudSyncDeployFinished { .. }) => other_finished = true,
            Msg::CloudSync(CloudSyncMsg::CloudSyncSnapshot(update)) => snapshots.push(update.clone()),
            _ => {}
        }
    }
    (progress, paused, other_finished, snapshots)
}

fn msg_text_for_leak_check(msg: &Msg) -> String {
    match msg {
        Msg::CloudSync(CloudSyncMsg::CloudSyncDeployProgress {
            detail,
            worker_url,
            storage,
            ..
        }) => format!("{detail} {worker_url:?} {storage:?}"),
        Msg::CloudSync(CloudSyncMsg::CloudSyncDeployFinished {
            result, ..
        }) => match result {
            Ok(info) => format!("{info:?}"),
            Err(message) => message.clone(),
        },
        Msg::CloudSync(CloudSyncMsg::CloudSyncDeployCheckpoint { checkpoint, .. }) => {
            format!("{checkpoint:?}")
        }
        Msg::CloudSync(CloudSyncMsg::CloudSyncSnapshot(update)) => format!("{update:?}"),
        _ => String::new(),
    }
}

fn assert_no_secrets_in_msgs(msgs: &[Msg], secrets: &[&str]) {
    for msg in msgs {
        let text = msg_text_for_leak_check(msg);
        for secret in secrets {
            if secret.is_empty() {
                continue;
            }
            assert!(
                !text.contains(secret),
                "后台回包不得包含敏感令牌/密钥"
            );
        }
    }
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn assert_no_text_in_dir(dir: &Path, needles: &[&str]) {
    if !dir.exists() {
        return;
    }
    let mut files = Vec::new();
    collect_files(dir, &mut files);
    for path in files {
        let bytes = fs::read(&path).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        for needle in needles {
            if needle.is_empty() {
                continue;
            }
            assert!(
                !text.contains(needle),
                "敏感令牌/密钥不得落盘：{}",
                path.display()
            );
        }
    }
}

fn assert_no_secret_in_dir_prefixed(dir: &Path, prefix: &str) {
    if !dir.exists() {
        return;
    }
    let mut files = Vec::new();
    collect_files(dir, &mut files);
    for path in files {
        let bytes = fs::read(&path).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            !text.contains(prefix),
            "敏感密钥前缀不得落盘：{}",
            path.display()
        );
    }
}

fn count_requests(requests: &[deploy_stub::RecordedRequest], method: &str, path: &str) -> usize {
    requests
        .iter()
        .filter(|request| request.method == method && request.path == path)
        .count()
}

fn setup_binding(metadata: &serde_json::Value) -> Option<String> {
    metadata
        .get("bindings")
        .and_then(|bindings| bindings.as_array())
        .and_then(|bindings| {
            bindings.iter().find(|binding| {
                binding.get("name").and_then(|name| name.as_str()) == Some("SETUP_TOKEN")
            })
        })
        .and_then(|binding| binding.get("text"))
        .and_then(|text| text.as_str())
        .map(str::to_string)
}

fn assert_setup_token_shape(token: &str) {
    assert_eq!(token.len(), 64, "SETUP_TOKEN 应为 64 位 hex 随机串");
    assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));
}

fn assert_state_has_no_failure(config_dir: &Path, library_id: &str) {
    let paths = SyncPaths::for_library(config_dir, library_id);
    if let Ok(state) = paths.load_state() {
        assert!(state.last_error.is_none(), "部署流程不得写入同步失败");
        let (failure, backoff, attempts) = read_persisted_failure(&state);
        assert!(failure.is_none());
        assert!(backoff.is_none());
        assert_eq!(attempts, 0);
    }
}

// ---------------------------------------------------------------- 1. 全流程

#[test]
fn cloud_sync_deploy_full_flow_saves_connection_triggers_sync_and_clears_checkpoint() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let article_id = capture_article(&backend, "自部署全流程", BASE_TEXT);
    let library_id = backend.info().id;
    let worker = worker_stub();
    let cf = cf_stub(&worker.base_url(), R2Mode::Available);
    let store = Arc::new(InMemorySecretStore::new());
    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let lib_target = target(&root, &library_id, 1);

    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: lib_target.clone(),
        token: API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    let (result, has_checkpoint, _pending_save) = wait_finished(&buf, 1);
    let info = result.expect("部署应成功");
    assert!(!has_checkpoint);
    assert_eq!(info.worker_url, worker.base_url());
    assert_eq!(info.storage, "r2");

    let msgs = buf.take_all();
    let (progress, paused, other_finished, snapshots) = collect_msgs(&msgs);
    assert!(!paused && !other_finished);
    assert!(progress.len() >= 3, "应收到真实步骤进度");
    let mut last_step = 0u8;
    for event in &progress {
        assert!(event.step >= last_step, "部署步骤不得倒退");
        last_step = event.step;
        assert!(event.elapsed_secs >= 0.0);
        assert!(!event.detail.is_empty(), "进度描述不得为空");
    }
    assert!(progress.iter().any(|event| event.step == 0));
    assert!(progress.iter().any(|event| event.step == 1));
    assert!(progress.iter().any(|event| event.step == 2));
    assert!(progress
        .iter()
        .any(|event| event.storage.as_deref() == Some("r2")));
    assert!(progress
        .iter()
        .any(|event| event.worker_url.as_deref() == Some(worker.base_url().as_str())));

    let snapshot = snapshots
        .iter()
        .find(|update| update.trigger == CloudSyncTrigger::SaveConnection)
        .expect("成功后应回发保存连接快照");
    let connection = snapshot.snapshot.connection.clone().expect("快照应包含连接");
    assert!(matches!(
        &connection,
        CloudConnectionConfig::SelfHosted { endpoint, .. } if endpoint == &worker.base_url()
    ));
    assert!(
        snapshot.outcome.is_none(),
        "部署收尾只保存连接，不在保存事务内执行同步"
    );
    assert!(snapshot.snapshot.last_failure.is_none());
    let connection_key = worker.connection_key();
    assert_eq!(
        snapshot.snapshot.key_hint.as_deref(),
        Some(format!("qk_••••{}", &connection_key[connection_key.len() - 4..]).as_str())
    );
    let _ = article_id;

    // CF 请求序列与幂等资源。
    let cf_requests = cf.cf_requests();
    assert_eq!(count_requests(&cf_requests, "GET", "/client/v4/user/tokens/verify"), 1);
    assert_eq!(count_requests(&cf_requests, "GET", "/client/v4/accounts"), 1);
    assert_eq!(
        count_requests(&cf_requests, "POST", "/client/v4/accounts/acc-example-01/workers/subdomain"),
        1
    );
    assert_eq!(
        count_requests(&cf_requests, "POST", "/client/v4/accounts/acc-example-01/d1/database"),
        1
    );
    assert_eq!(
        count_requests(&cf_requests, "POST", "/client/v4/accounts/acc-example-01/r2/buckets"),
        1
    );
    let put_path = format!(
        "/client/v4/accounts/acc-example-01/workers/scripts/{DEFAULT_WORKER_NAME}"
    );
    assert_eq!(count_requests(&cf_requests, "PUT", &put_path), 1);
    assert_eq!(
        count_requests(
            &cf_requests,
            "POST",
            &format!("{put_path}/subdomain")
        ),
        1
    );
    let d1_created = cf.d1_count();
    assert_eq!(d1_created, 1);
    let migrations = count_requests(
        &cf_requests,
        "POST",
        "/client/v4/accounts/acc-example-01/d1/database/d1-uuid-example-0001/query",
    );
    assert_eq!(migrations, 4);
    assert_eq!(cf.r2_bucket_count(), 1);

    // Worker 上传携带随机 SETUP_TOKEN 且与 setup 使用的完全一致；首次上传携带迁移。
    let setup_token = cf.uploaded_setup_token().expect("上传应包含 SETUP_TOKEN");
    assert_setup_token_shape(&setup_token);
    let metadata = cf.upload_metadata();
    assert_eq!(metadata.len(), 1);
    assert!(metadata[0].get("migrations").is_some(), "首次上传应携带迁移");
    assert_eq!(setup_binding(&metadata[0]).as_deref(), Some(setup_token.as_str()));
    assert_eq!(worker.setup_count(), 1);
    assert_eq!(worker.setup_tokens(), vec![setup_token.clone()]);
    assert!(
        worker.head().is_none(),
        "部署收尾（complete_pending_save）期间不得发起首次同步网络请求"
    );

    // 连接保存事务：connection.json 只含地址；密钥只进隔离凭据存储。
    let saved_path = connection_path(&config_dir, &library_id);
    assert!(saved_path.is_file());
    let raw_connection = fs::read_to_string(&saved_path).unwrap();
    assert!(raw_connection.contains(&worker.base_url()));
    assert!(!raw_connection.contains(&connection_key));
    assert!(!raw_connection.contains("qk_"));
    assert_eq!(
        load_connection(&config_dir, &library_id),
        Some(connection.clone())
    );
    let account = secret_account_for(Edition::Dev, &library_id, &connection);
    assert_eq!(store.accounts(), vec![account.clone()]);
    let stored = store.load(&account).unwrap().expect("连接密钥应写入凭据存储");
    assert_eq!(
        CloudSecret::from_store_str(&stored).unwrap(),
        CloudSecret::self_hosted(connection_key.clone())
    );
    assert!(!format!("{:?}", store).contains(&connection_key));

    // 检查点已删除、状态无失败、全目录无敏感令牌/密钥。
    assert!(!deploy_checkpoint_path(&config_dir, &library_id).exists());
    assert_eq!(load_deploy_checkpoint(&config_dir, &library_id), None);
    assert_state_has_no_failure(&config_dir, &library_id);
    let state = SyncPaths::for_library(&config_dir, &library_id)
        .load_state()
        .unwrap();
    assert!(state.sync_enabled);
    assert!(state.last_error.is_none());
    // U1：部署完成保存连接后必须能查到真实容量（选择页/运行态不永久「正在统计…」）。
    scheduler.submit(CloudSyncJob::CloudSyncCapacity {
        target: lib_target.clone(),
        scope: fullfold_core::sync::SyncScope::default(),
    });
    let capacity = wait_capacity(&buf, 1).expect("部署后容量查询应返回真实数据");
    let total_items =
        capacity.usage.images.count + capacity.usage.clips.count + capacity.usage.videos.count;
    assert!(total_items > 0, "部署测试库应统计到真实分类条目");
    assert_eq!(
        capacity.selected_bytes,
        capacity.usage.images.bytes + capacity.usage.clips.bytes
    );
    assert!(
        capacity.estimated_upload_bytes > 0
            && capacity.estimated_upload_bytes <= capacity.selected_bytes,
        "预计上传按远端去重估算"
    );
    assert!(capacity.cloud_used_bytes.is_some(), "空远端可读时应给出云端已用");

    assert_no_secrets_in_msgs(
        &msgs,
        &[API_TOKEN, setup_token.as_str(), connection_key.as_str()],
    );
    assert_no_text_in_dir(
        &config_dir,
        &[API_TOKEN, setup_token.as_str(), connection_key.as_str(), "qk_"],
    );
    assert_no_secret_in_dir_prefixed(&config_dir, "qk_");
    assert_no_text_in_dir(
        &root,
        &[API_TOKEN, setup_token.as_str(), connection_key.as_str(), "qk_"],
    );

    // UI 状态：应用快照后已连接、SelfHosted 地址正确且已同步。
    let mut ui_state = CloudSyncState::new();
    ui_state.reset_for_library(Some(library_id.clone()));
    assert_eq!(ui_state.library_gen, 1);
    assert!(ui_state.apply_update(snapshot.clone(), 1_800_000_000_000));
    assert!(ui_state.connected());
    // U1：容量回包后容量有值、分类库存就绪，空库也可手动开始。
    assert!(ui_state.apply_capacity(1, Ok(capacity)));
    assert!(ui_state.capacity.is_some());
    assert!(ui_state.scope_view().inventory.is_some());
    assert!(ui_state.scope_view().evaluation().can_start);
    // 新连接保存后先处于「待选范围」，明确开始前不算已同步、零上传。
    assert!(!ui_state.scope_started());
    assert_eq!(ui_state.status, CloudSyncStatus::Disabled);
    assert_eq!(ui_state.connection.as_ref().map(|c| c.address_summary()), Some(worker.base_url()));
    assert!(ui_state.key_hint.is_some());
    let mut ui = fullfold_app::bg::cloud_sync::CloudSyncUiState::new();
    ui.reset_for_entry(false);
    ui.navigate(fullfold_app::bg::cloud_sync::CloudSyncScene::DeployWizard);
    ui.deploy.start();
    ui.deploy.apply_progress(2, 1.0, "连接服务".to_string());
    ui.finish_save();
    // 部署完成保存连接后同样先进入首次选择页（不绕过范围门直接运行同步）。
    assert_eq!(ui.scene, fullfold_app::bg::cloud_sync::CloudSyncScene::ScopeChoose);
    assert_eq!(
        ui_state.scope_view().entry_scene(),
        fullfold_app::bg::cloud_sync::CloudSyncScene::ScopeChoose
    );
    assert_eq!(ui.deploy, fullfold_app::bg::cloud_sync::DeployProgress::default());
    // 未明确开始时 force_full 追赶也不可绕过门：零上传。
    scheduler.submit(CloudSyncJob::CloudSyncAutoTick {
        target: lib_target.clone(),
        foreground: true,
        pending_local_change: false,
        force_full: true,
    });
    let blocked = wait_snapshot(&buf, 1);
    assert_eq!(blocked.trigger, CloudSyncTrigger::AutoSync);
    assert_eq!(
        blocked.outcome.as_ref().map(|outcome| outcome.kind),
        Some(CloudSyncOutcomeKind::ScopeNotStarted)
    );
    assert!(worker.head().is_none(), "未开始前零上传");
    // 用户明确开始同步后才上传首个提交。
    scheduler.submit(CloudSyncJob::CloudSyncStartScope {
        target: lib_target.clone(),
        scope: fullfold_core::sync::SyncScope::default(),
    });
    let sync_update = wait_snapshot(&buf, 1);
    assert_eq!(sync_update.trigger, CloudSyncTrigger::SetOptions);
    assert_eq!(
        sync_update.outcome.as_ref().map(|outcome| outcome.kind),
        Some(CloudSyncOutcomeKind::Uploaded)
    );
    let head = worker.head().expect("明确开始后应上传首个提交");
    assert_eq!(head.seq, 1);
    scheduler.shutdown(Duration::from_millis(400));
}

// ---------------------------------------------------------------- 2. 暂停 / 续跑

#[test]
fn cloud_sync_deploy_pause_resume_reuses_resources_and_setup_token() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let library_id = backend.info().id;
    let worker = worker_stub();
    let cf = cf_stub(&worker.base_url(), R2Mode::Available);
    let store = Arc::new(InMemorySecretStore::new());
    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let lib_target = target(&root, &library_id, 1);

    let put_path = format!(
        "/client/v4/accounts/acc-example-01/workers/scripts/{DEFAULT_WORKER_NAME}"
    );
    let enable_path = format!("{put_path}/subdomain");
    cf.hold_next("POST", &enable_path);

    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: lib_target.clone(),
        token: API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    assert!(cf.wait_held(WAIT), "部署应到达启用 workers.dev 子域请求");
    scheduler.submit(CloudSyncJob::CloudSyncDeployPause {
        target: lib_target.clone(),
    });
    cf.release_hold();
    assert!(wait_paused(&buf, 1), "应收到暂停回包");
    assert!(!buf.has_any(|msg| matches!(
        msg,
        Msg::CloudSync(CloudSyncMsg::CloudSyncDeployFinished { library_gen: 1, .. })
    )));

    // 检查点落盘（非密）且无失败/连接污染。
    let checkpoint = load_deploy_checkpoint(&config_dir, &library_id).expect("暂停应持久化检查点");
    assert_eq!(checkpoint.v, 1);
    assert!(checkpoint.account_id.is_some());
    assert!(checkpoint.d1_database_id.is_some());
    assert!(checkpoint.d1_migrated);
    assert!(checkpoint.r2_bucket.is_some());
    assert!(checkpoint.worker_uploaded);
    assert!(checkpoint.worker_subdomain_enabled);
    assert!(!checkpoint.setup_done);
    assert!(!connection_path(&config_dir, &library_id).exists());
    assert!(store.accounts().is_empty());
    assert!(!SyncPaths::for_library(&config_dir, &library_id).state_path().exists());
    assert_eq!(worker.setup_count(), 0);
    assert_eq!(cf.upload_count(), 1);
    let first_setup_token = cf.uploaded_setup_token().expect("首次上传应携带 SETUP_TOKEN");
    assert_setup_token_shape(&first_setup_token);
    assert_no_text_in_dir(
        &config_dir,
        &[API_TOKEN, first_setup_token.as_str(), worker.connection_key().as_str()],
    );
    let cf_after_pause = cf.cf_requests();
    assert_eq!(
        count_requests(&cf_after_pause, "POST", "/client/v4/accounts/acc-example-01/d1/database"),
        1
    );
    assert_eq!(
        count_requests(&cf_after_pause, "POST", "/client/v4/accounts/acc-example-01/r2/buckets"),
        1
    );
    assert_eq!(count_requests(&cf_after_pause, "PUT", &put_path), 1);
    assert_eq!(count_requests(&cf_after_pause, "POST", &enable_path), 1);

    // 续跑：不重复创建 D1/R2、不重放迁移、沿用同会话 SETUP_TOKEN，最终成功。
    scheduler.submit(CloudSyncJob::CloudSyncDeployResume {
        target: lib_target.clone(),
        token: Some(API_TOKEN.to_string()),
        api_base_override: Some(cf.base_url()),
    });
    let (result, has_checkpoint, _pending_save) = wait_finished(&buf, 1);
    let info = result.expect("续跑应成功");
    assert!(!has_checkpoint);
    assert_eq!(info.worker_url, worker.base_url());
    assert_eq!(info.storage, "r2");
    assert_eq!(worker.setup_count(), 1);
    let second_setup_token = cf.uploaded_setup_token().expect("续跑应上传 SETUP_TOKEN");
    assert_eq!(
        second_setup_token, first_setup_token,
        "同会话续跑应沿用内存中的 SETUP_TOKEN"
    );
    let metadata = cf.upload_metadata();
    assert_eq!(metadata.len(), 2);
    assert!(metadata[0].get("migrations").is_some());
    assert!(metadata[1].get("migrations").is_none(), "续跑重传不得携带迁移");
    assert_eq!(
        setup_binding(&metadata[1]).as_deref(),
        Some(first_setup_token.as_str())
    );

    let all_cf = cf.cf_requests();
    assert_eq!(count_requests(&all_cf, "GET", "/client/v4/user/tokens/verify"), 1);
    assert_eq!(count_requests(&all_cf, "GET", "/client/v4/accounts"), 1);
    assert_eq!(
        count_requests(&all_cf, "POST", "/client/v4/accounts/acc-example-01/workers/subdomain"),
        1
    );
    assert_eq!(
        count_requests(&all_cf, "POST", "/client/v4/accounts/acc-example-01/d1/database"),
        1
    );
    assert_eq!(
        count_requests(&all_cf, "POST", "/client/v4/accounts/acc-example-01/r2/buckets"),
        1
    );
    assert_eq!(
        count_requests(&all_cf, "POST", "/client/v4/accounts/acc-example-01/d1/database/d1-uuid-example-0001/query"),
        4,
        "续跑不得重复执行迁移"
    );
    assert_eq!(count_requests(&all_cf, "PUT", &put_path), 2);
    assert_eq!(count_requests(&all_cf, "POST", &enable_path), 1, "续跑应跳过已启用子域");

    assert!(!deploy_checkpoint_path(&config_dir, &library_id).exists());
    let connection = load_connection(&config_dir, &library_id).expect("应保存连接");
    assert!(matches!(
        &connection,
        CloudConnectionConfig::SelfHosted { endpoint, .. } if endpoint == &worker.base_url()
    ));
    let account = secret_account_for(Edition::Dev, &library_id, &connection);
    assert_eq!(
        CloudSecret::from_store_str(&store.load(&account).unwrap().unwrap()).unwrap(),
        CloudSecret::self_hosted(worker.connection_key())
    );
    let msgs = buf.take_all();
    let (progress, paused, other_finished, snapshots) = collect_msgs(&msgs);
    assert!(!paused && !other_finished);
    assert!(progress.iter().any(|event| event.step == 2));
    assert!(snapshots
        .iter()
        .any(|update| update.trigger == CloudSyncTrigger::SaveConnection
            && update.snapshot.last_failure.is_none()));
    assert_state_has_no_failure(&config_dir, &library_id);
    assert_no_secrets_in_msgs(
        &msgs,
        &[
            API_TOKEN,
            first_setup_token.as_str(),
            worker.connection_key().as_str(),
        ],
    );
    assert_no_text_in_dir(
        &config_dir,
        &[API_TOKEN, first_setup_token.as_str(), worker.connection_key().as_str(), "qk_"],
    );
    assert_no_text_in_dir(
        &root,
        &[API_TOKEN, first_setup_token.as_str(), worker.connection_key().as_str(), "qk_"],
    );
    scheduler.shutdown(Duration::from_millis(400));
}

// ---------------------------------------------------------------- 3. 失败 / 重启续跑

#[test]
fn cloud_sync_deploy_network_failure_persists_checkpoint_and_restart_resumes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let library_id = backend.info().id;
    let worker = worker_stub();
    let cf = cf_stub(&worker.base_url(), R2Mode::Available);
    let store = Arc::new(InMemorySecretStore::new());
    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let lib_target = target(&root, &library_id, 1);

    let put_path = format!(
        "/client/v4/accounts/acc-example-01/workers/scripts/{DEFAULT_WORKER_NAME}"
    );
    let enable_path = format!("{put_path}/subdomain");
    // 首次上传成功后，启用子域请求网络中断。
    cf.push_drop_fault("POST", &enable_path);

    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: lib_target.clone(),
        token: API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    let (result, has_checkpoint, _pending_save) = wait_finished(&buf, 1);
    assert_eq!(result.unwrap_err(), DEPLOY_INTERRUPTED_MESSAGE);
    assert!(has_checkpoint, "网络失败应保留检查点");
    assert_eq!(worker.setup_count(), 0);

    let checkpoint = load_deploy_checkpoint(&config_dir, &library_id).expect("失败应持久化检查点");
    assert!(checkpoint.account_id.is_some());
    assert!(checkpoint.d1_database_id.is_some());
    assert!(checkpoint.d1_migrated);
    assert!(checkpoint.r2_bucket.is_some());
    assert!(checkpoint.worker_uploaded);
    assert!(!checkpoint.worker_subdomain_enabled);
    assert!(!checkpoint.setup_done);
    assert!(!connection_path(&config_dir, &library_id).exists());
    assert!(store.accounts().is_empty());
    assert_state_has_no_failure(&config_dir, &library_id);
    assert!(!SyncPaths::for_library(&config_dir, &library_id).state_path().exists());
    let first_setup_token = cf.uploaded_setup_token().expect("首次上传应携带 SETUP_TOKEN");
    assert_setup_token_shape(&first_setup_token);
    let first_msgs = buf.take_all();
    let (first_progress, first_paused, first_finished, first_snapshots) =
        collect_msgs(&first_msgs);
    assert!(!first_paused && !first_finished);
    assert!(first_progress.iter().any(|event| event.step == 1));
    assert!(first_snapshots.is_empty(), "失败不得触发连接快照");
    assert_no_secrets_in_msgs(
        &first_msgs,
        &[API_TOKEN, first_setup_token.as_str(), worker.connection_key().as_str()],
    );
    assert_no_text_in_dir(
        &config_dir,
        &[API_TOKEN, first_setup_token.as_str(), worker.connection_key().as_str(), "qk_"],
    );

    // 模拟重启：新调度器从磁盘检查点加载并重新输入令牌续跑。
    scheduler.shutdown(Duration::from_millis(400));
    let (mut restarted, buf2) = start_scheduler(config_dir.clone(), store.clone());
    restarted.submit(CloudSyncJob::CloudSyncDeployResume {
        target: lib_target.clone(),
        token: Some(API_TOKEN.to_string()),
        api_base_override: Some(cf.base_url()),
    });
    let (result2, has_checkpoint2, _pending_save2) = wait_finished(&buf2, 1);
    let info = result2.expect("重启后续跑应成功");
    assert!(!has_checkpoint2);
    assert_eq!(info.worker_url, worker.base_url());
    assert_eq!(info.storage, "r2");
    assert_eq!(worker.setup_count(), 1);
    let new_setup_token = cf.uploaded_setup_token().expect("续跑应上传新 SETUP_TOKEN");
    assert_setup_token_shape(&new_setup_token);
    assert_ne!(new_setup_token, first_setup_token, "重启后内存令牌已清，应生成新 SETUP_TOKEN");
    assert_eq!(worker.setup_tokens(), vec![new_setup_token.clone()]);

    let metadata = cf.upload_metadata();
    assert_eq!(metadata.len(), 2);
    assert!(metadata[0].get("migrations").is_some());
    assert!(metadata[1].get("migrations").is_none());
    assert_eq!(
        setup_binding(&metadata[1]).as_deref(),
        Some(new_setup_token.as_str())
    );

    let all_cf = cf.cf_requests();
    assert_eq!(
        count_requests(&all_cf, "POST", "/client/v4/accounts/acc-example-01/d1/database"),
        1,
        "重启续跑不得重复创建 D1"
    );
    assert_eq!(
        count_requests(&all_cf, "POST", "/client/v4/accounts/acc-example-01/r2/buckets"),
        1,
        "重启续跑不得重复创建 R2"
    );
    assert_eq!(
        count_requests(&all_cf, "POST", "/client/v4/accounts/acc-example-01/d1/database/d1-uuid-example-0001/query"),
        4,
        "重启续跑不得重放迁移"
    );
    assert_eq!(count_requests(&all_cf, "PUT", &put_path), 2);
    assert_eq!(count_requests(&all_cf, "POST", &enable_path), 2);

    assert!(!deploy_checkpoint_path(&config_dir, &library_id).exists());
    let connection = load_connection(&config_dir, &library_id).expect("应保存连接");
    let account = secret_account_for(Edition::Dev, &library_id, &connection);
    assert_eq!(
        CloudSecret::from_store_str(&store.load(&account).unwrap().unwrap()).unwrap(),
        CloudSecret::self_hosted(worker.connection_key())
    );
    let msgs2 = buf2.take_all();
    assert_no_secrets_in_msgs(
        &msgs2,
        &[
            API_TOKEN,
            first_setup_token.as_str(),
            new_setup_token.as_str(),
            worker.connection_key().as_str(),
        ],
    );
    assert_no_text_in_dir(
        &config_dir,
        &[
            API_TOKEN,
            first_setup_token.as_str(),
            new_setup_token.as_str(),
            worker.connection_key().as_str(),
        ],
    );
    assert_state_has_no_failure(&config_dir, &library_id);
    restarted.shutdown(Duration::from_millis(400));
}

// ---------------------------------------------------------------- 4. 令牌无效人话

#[test]
fn cloud_sync_deploy_invalid_token_maps_human_error_without_leaking() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let library_id = backend.info().id;
    let cf = cf_stub("http://127.0.0.1:9", R2Mode::Available);
    let store = Arc::new(InMemorySecretStore::new());
    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let lib_target = target(&root, &library_id, 1);

    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: lib_target.clone(),
        token: WRONG_API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    let (result, has_checkpoint, _pending_save) = wait_finished(&buf, 1);
    assert_eq!(result.unwrap_err(), DEPLOY_INVALID_TOKEN_MESSAGE);
    assert!(!has_checkpoint);
    let msgs = buf.take_all();
    let (progress, paused, other_finished, snapshots) = collect_msgs(&msgs);
    assert!(!paused && !other_finished);
    assert!(progress.iter().all(|event| event.step == 0));
    assert!(snapshots.is_empty());
    assert_no_secrets_in_msgs(
        &msgs,
        &[WRONG_API_TOKEN, API_TOKEN],
    );
    let cf_requests = cf.cf_requests();
    assert_eq!(
        count_requests(&cf_requests, "GET", "/client/v4/user/tokens/verify"),
        1
    );
    assert_eq!(cf_requests.len(), 1, "令牌无效后不得继续请求账号/资源");
    assert!(!deploy_checkpoint_path(&config_dir, &library_id).exists());
    assert!(!connection_path(&config_dir, &library_id).exists());
    assert!(store.accounts().is_empty());
    assert!(!SyncPaths::for_library(&config_dir, &library_id).state_path().exists());
    assert_no_text_in_dir(&config_dir, &[WRONG_API_TOKEN, API_TOKEN, "qk_"]);
    assert_no_text_in_dir(&root, &[WRONG_API_TOKEN, API_TOKEN, "qk_"]);
    scheduler.shutdown(Duration::from_millis(400));
}

// ---------------------------------------------------------------- 5. 取消 / 切库 / 退出

#[test]
fn cloud_sync_deploy_cancel_is_silent_and_keeps_state_clean() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let library_id = backend.info().id;
    let worker = worker_stub();
    let cf = cf_stub(&worker.base_url(), R2Mode::Available);
    let store = Arc::new(InMemorySecretStore::new());
    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let lib_target = target(&root, &library_id, 1);

    cf.hold_next("GET", "/client/v4/user/tokens/verify");
    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: lib_target.clone(),
        token: API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    assert!(cf.wait_held(WAIT), "部署应到达令牌校验请求");
    scheduler.submit(CloudSyncJob::CloudSyncDeployCancel {
        target: lib_target.clone(),
    });
    cf.release_hold();
    scheduler.shutdown(Duration::from_millis(800));

    let msgs = buf.take_all();
    let (_progress, paused, finished, snapshots) = collect_msgs(&msgs);
    assert!(!paused, "取消不得回发暂停");
    assert!(!finished, "取消不得回发完成/失败");
    assert!(snapshots.is_empty());
    assert_no_secrets_in_msgs(&msgs, &[API_TOKEN]);
    let cf_requests = cf.cf_requests();
    assert_eq!(
        count_requests(&cf_requests, "GET", "/client/v4/user/tokens/verify"),
        1
    );
    assert_eq!(cf_requests.len(), 1, "取消后不得继续创建资源");
    assert_eq!(worker.setup_count(), 0);
    assert!(!deploy_checkpoint_path(&config_dir, &library_id).exists());
    assert!(!connection_path(&config_dir, &library_id).exists());
    assert!(store.accounts().is_empty());
    assert!(!SyncPaths::for_library(&config_dir, &library_id).state_path().exists());
    assert_no_text_in_dir(&config_dir, &[API_TOKEN, "qk_", worker.connection_key().as_str()]);
}

#[test]
fn cloud_sync_deploy_library_switch_cancels_and_isolates_new_library() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("lib_a");
    let root_b = tmp.path().join("lib_b");
    let config_dir = tmp.path().join("config");
    let backend_a = Fullfold::open(&root_a).unwrap();
    let backend_b = Fullfold::open(&root_b).unwrap();
    let library_a = backend_a.info().id;
    let library_b = backend_b.info().id;
    assert_ne!(library_a, library_b);
    let worker = worker_stub();
    let cf = cf_stub(&worker.base_url(), R2Mode::Available);
    let store = Arc::new(InMemorySecretStore::new());
    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let target_a = target(&root_a, &library_a, 1);
    let target_b = target(&root_b, &library_b, 2);

    cf.hold_next("GET", "/client/v4/user/tokens/verify");
    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: target_a.clone(),
        token: API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    assert!(cf.wait_held(WAIT), "部署应到达令牌校验请求");
    // 切库：新库刷新任务取消旧代次部署并隔离，不污染新库状态。
    scheduler.submit(CloudSyncJob::CloudSyncRefresh {
        target: target_b.clone(),
    });
    let snapshot_b = wait_snapshot(&buf, 2);
    assert!(!snapshot_b.snapshot.syncing);
    assert!(snapshot_b.snapshot.connection.is_none());
    assert!(snapshot_b.snapshot.last_failure.is_none());
    cf.release_hold();
    scheduler.shutdown(Duration::from_millis(800));

    let msgs = buf.take_all();
    let (_progress, paused, finished, snapshots) = collect_msgs(&msgs);
    assert!(!paused, "切库取消不得回发暂停");
    assert!(!finished, "旧代次部署不得回发完成/失败");
    assert!(snapshots.iter().all(|update| update.snapshot.library_gen == 2));
    assert_no_secrets_in_msgs(&msgs, &[API_TOKEN]);
    let cf_requests = cf.cf_requests();
    assert_eq!(
        count_requests(&cf_requests, "GET", "/client/v4/user/tokens/verify"),
        1
    );
    assert_eq!(cf_requests.len(), 1, "切库后旧部署不得继续创建资源");
    assert_eq!(worker.setup_count(), 0);
    assert!(!deploy_checkpoint_path(&config_dir, &library_a).exists());
    assert!(!deploy_checkpoint_path(&config_dir, &library_b).exists());
    assert!(!connection_path(&config_dir, &library_a).exists());
    assert!(!connection_path(&config_dir, &library_b).exists());
    assert!(store.accounts().is_empty());
    assert!(!SyncPaths::for_library(&config_dir, &library_a).state_path().exists());
    assert!(!SyncPaths::for_library(&config_dir, &library_b).state_path().exists());
    assert_no_text_in_dir(&config_dir, &[API_TOKEN, "qk_", worker.connection_key().as_str()]);
    assert_no_text_in_dir(&root_a, &[API_TOKEN, "qk_"]);
    assert_no_text_in_dir(&root_b, &[API_TOKEN, "qk_"]);
}

#[test]
fn cloud_sync_deploy_stop_cancels_bounded_and_clears_memory() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let library_id = backend.info().id;
    let worker = worker_stub();
    let cf = cf_stub(&worker.base_url(), R2Mode::Available);
    let store = Arc::new(InMemorySecretStore::new());
    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let lib_target = target(&root, &library_id, 1);

    cf.hold_next("GET", "/client/v4/user/tokens/verify");
    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: lib_target.clone(),
        token: API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    assert!(cf.wait_held(WAIT), "部署应到达令牌校验请求");
    let started = Instant::now();
    scheduler.submit(CloudSyncJob::CloudSyncStop {
        target: lib_target.clone(),
    });
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "退出等待应有界"
    );
    cf.release_hold();
    std::thread::sleep(Duration::from_millis(150));
    let msgs = buf.take_all();
    let (_progress, paused, finished, snapshots) = collect_msgs(&msgs);
    assert!(!paused && !finished && snapshots.is_empty());
    assert_no_secrets_in_msgs(&msgs, &[API_TOKEN]);
    assert!(!deploy_checkpoint_path(&config_dir, &library_id).exists());
    assert!(!connection_path(&config_dir, &library_id).exists());
    assert!(store.accounts().is_empty());
    assert_no_text_in_dir(&config_dir, &[API_TOKEN, "qk_"]);
    // Stop 后再次 Load：无活动部署/内存令牌，仅返回库外（空）检查点。
    scheduler.submit(CloudSyncJob::CloudSyncDeployLoad {
        target: lib_target.clone(),
    });
    let msg = buf
        .wait_remove(
            |msg| matches!(msg, Msg::CloudSync(CloudSyncMsg::CloudSyncDeployCheckpoint { .. })),
            WAIT,
        )
        .expect("等待检查点读取回包");
    match msg {
        Msg::CloudSync(CloudSyncMsg::CloudSyncDeployCheckpoint { checkpoint, .. }) => {
            assert!(checkpoint.is_none());
        }
        _ => unreachable!(),
    }
    scheduler.shutdown(Duration::from_millis(400));
}

// ---------------------------------------------------------------- 6. 更换存储 / 保存失败

#[test]
fn cloud_sync_deploy_replaces_existing_connection_and_preserves_sync_videos() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let library_id = backend.info().id;
    let worker = worker_stub();
    let cf = cf_stub(&worker.base_url(), R2Mode::Available);
    let store = Arc::new(InMemorySecretStore::new());

    // 预置旧连接与旧凭据（模拟已有存储被「更换存储」替换）。
    let old_config = CloudConnectionConfig::new_s3(
        "旧存储",
        "https://s3.example.com",
        "old-bucket",
        "auto",
        "fullfold",
    );
    save_connection(&config_dir, &library_id, &old_config).unwrap();
    let old_secret = CloudSecret::s3(
        "example-old-access-key",
        "example-old-secret-value",
    );
    let old_account = secret_account_for(Edition::Dev, &library_id, &old_config);
    store
        .save(&old_account, &old_secret.to_store_string().unwrap())
        .unwrap();
    let paths = SyncPaths::for_library(&config_dir, &library_id);
    let mut prior_state = LibrarySyncState::new(library_id.clone());
    prior_state.sync_enabled = true;
    prior_state.sync_scope = fullfold_core::sync::SyncScope {
        videos: true,
        ..Default::default()
    };
    prior_state.sync_start = fullfold_core::sync::SyncStartState::Started;
    paths.save_state(&prior_state).unwrap();

    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let lib_target = target(&root, &library_id, 1);
    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: lib_target.clone(),
        token: API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    let (result, _, _) = wait_finished(&buf, 1);
    let info = result.expect("更换存储部署应成功");
    assert_eq!(info.worker_url, worker.base_url());

    let consumer = load_connection(&config_dir, &library_id).expect("应替换为新连接");
    assert!(matches!(
        &consumer,
        CloudConnectionConfig::SelfHosted { endpoint, .. } if endpoint == &worker.base_url()
    ));
    // 旧凭据已删除，新凭据仅存隔离存储。
    assert_eq!(store.load(&old_account).unwrap(), None);
    let new_account = secret_account_for(Edition::Dev, &library_id, &consumer);
    assert_ne!(new_account, old_account);
    assert_eq!(store.accounts(), vec![new_account.clone()]);
    assert_eq!(
        CloudSecret::from_store_str(&store.load(&new_account).unwrap().unwrap()).unwrap(),
        CloudSecret::self_hosted(worker.connection_key())
    );
    let state = paths.load_state().unwrap();
    // 新连接保存后一律待选范围（默认图像/剪藏开、视频关），用户明确开始前零上传。
    assert_eq!(state.sync_start, fullfold_core::sync::SyncStartState::NotStarted);
    assert_eq!(state.sync_scope, fullfold_core::sync::SyncScope::default());
    assert!(state.sync_enabled);
    assert!(state.last_error.is_none());
    assert!(!deploy_checkpoint_path(&config_dir, &library_id).exists());
    let msgs = buf.take_all();
    let (_, _, _, snapshots) = collect_msgs(&msgs);
    assert!(snapshots.iter().any(|update| {
        update.trigger == CloudSyncTrigger::SaveConnection
            && !update.snapshot.sync_videos
            && update.snapshot.sync_start == fullfold_core::sync::SyncStartState::NotStarted
            && matches!(
                update.snapshot.connection.as_ref(),
                Some(CloudConnectionConfig::SelfHosted { endpoint, .. }) if endpoint == &worker.base_url()
            )
    }));
    let setup_token = cf.uploaded_setup_token().unwrap();
    assert_no_text_in_dir(
        &config_dir,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
            "example-old-access-key",
            "example-old-secret-value",
            "qk_",
        ],
    );
    scheduler.shutdown(Duration::from_millis(400));
}

struct ToggleFailStore {
    inner: InMemorySecretStore,
    fail_save: AtomicBool,
}

impl ToggleFailStore {
    fn accounts(&self) -> Vec<String> {
        self.inner.accounts()
    }

    fn new() -> Self {
        Self {
            inner: InMemorySecretStore::new(),
            fail_save: AtomicBool::new(false),
        }
    }

    fn set_fail_save(&self, fail: bool) {
        self.fail_save.store(fail, Ordering::SeqCst);
    }
}

impl SecretStore for ToggleFailStore {
    fn save(&self, account: &str, value: &str) -> Result<(), String> {
        if self.fail_save.load(Ordering::SeqCst) {
            return Err("示例钥匙串写入失败".to_string());
        }
        self.inner.save(account, value)
    }

    fn load(&self, account: &str) -> Result<Option<String>, String> {
        self.inner.load(account)
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        self.inner.delete(account)
    }
}

/// 选择性失败凭据存储：模拟「待保存临时条目可写入钥匙串，但连接凭据写入失败」。
struct SelectiveFailStore {
    inner: InMemorySecretStore,
    fail_save: AtomicBool,
    allowed_account: Mutex<Option<String>>,
}

impl SelectiveFailStore {
    fn new() -> Self {
        Self {
            inner: InMemorySecretStore::new(),
            fail_save: AtomicBool::new(false),
            allowed_account: Mutex::new(None),
        }
    }

    fn set_fail_save(&self, fail: bool) {
        self.fail_save.store(fail, Ordering::SeqCst);
    }

    fn set_allowed_account(&self, account: Option<String>) {
        *self.allowed_account.lock().unwrap() = account;
    }

    fn accounts(&self) -> Vec<String> {
        self.inner.accounts()
    }
}

impl SecretStore for SelectiveFailStore {
    fn save(&self, account: &str, value: &str) -> Result<(), String> {
        let allowed = self.allowed_account.lock().unwrap().clone();
        if self.fail_save.load(Ordering::SeqCst) && allowed.as_deref() != Some(account) {
            return Err("示例连接凭据写入失败".to_string());
        }
        self.inner.save(account, value)
    }

    fn load(&self, account: &str) -> Result<Option<String>, String> {
        self.inner.load(account)
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        self.inner.delete(account)
    }
}

#[test]
fn cloud_sync_deploy_save_failure_keeps_pending_result_and_retries_save_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let library_id = backend.info().id;
    let worker = worker_stub();
    let cf = cf_stub(&worker.base_url(), R2Mode::Available);
    let toggle = Arc::new(ToggleFailStore::new());
    let store: Arc<ToggleFailStore> = toggle.clone();

    let old_config = CloudConnectionConfig::new_self_hosted("旧自部署", "https://old.example.com");
    save_connection(&config_dir, &library_id, &old_config).unwrap();
    let old_account = secret_account_for(Edition::Dev, &library_id, &old_config);
    let old_secret = CloudSecret::self_hosted("qk_old_example_key_1234");
    store
        .save(&old_account, &old_secret.to_store_string().unwrap())
        .unwrap();
    toggle.set_fail_save(true);

    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let lib_target = target(&root, &library_id, 1);
    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: lib_target.clone(),
        token: API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    let (result, has_checkpoint, pending_save) = wait_finished(&buf, 1);
    let message = result.expect_err("凭据写入失败应返回人话错误");
    assert!(message.contains("保存云同步凭据失败"), "{message}");
    assert!(has_checkpoint, "保存失败必须保留检查点");
    assert!(pending_save, "保存失败必须保留待保存部署结果");
    let setup_token = cf.uploaded_setup_token().unwrap();
    for secret in [
        API_TOKEN,
        setup_token.as_str(),
        worker.connection_key().as_str(),
        "qk_old_example_key_1234",
    ] {
        assert!(!message.contains(secret), "错误文案不得包含敏感值");
    }
    // 旧连接与旧凭据保持不变；新连接未落盘；检查点保留且已完成初始化。
    assert_eq!(
        load_connection(&config_dir, &library_id),
        Some(old_config.clone())
    );
    assert_eq!(store.accounts(), vec![old_account.clone()]);
    assert!(store.load(&old_account).unwrap().is_some());
    let checkpoint = load_deploy_checkpoint(&config_dir, &library_id).expect("保存失败必须保留检查点");
    assert!(checkpoint.setup_done);
    assert_eq!(
        checkpoint.worker_url.as_deref(),
        Some(worker.base_url().as_str())
    );
    assert_eq!(worker.setup_count(), 1, "部署本身成功但本地保存失败");
    assert!(!SyncPaths::for_library(&config_dir, &library_id).state_path().exists());
    let cf_after_deploy = cf.cf_requests().len();
    let first_msgs = buf.take_all();
    assert_no_secrets_in_msgs(
        &first_msgs,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
            "qk_old_example_key_1234",
        ],
    );
    assert_no_text_in_dir(
        &config_dir,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
            "qk_old_example_key_1234",
            "qk_",
        ],
    );

    // 重试：只重跑保存事务，不再请求 Cloudflare / setup，也不命中 409 already_initialized。
    toggle.set_fail_save(false);
    scheduler.submit(CloudSyncJob::CloudSyncDeployResume {
        target: lib_target.clone(),
        token: Some(API_TOKEN.to_string()),
        api_base_override: Some(cf.base_url()),
    });
    let (result2, has_checkpoint2, pending_save2) = wait_finished(&buf, 1);
    let info = result2.expect("重试保存应成功连接");
    assert!(!has_checkpoint2);
    assert!(!pending_save2);
    assert_eq!(info.worker_url, worker.base_url());
    assert_eq!(info.storage, "r2");
    assert_eq!(
        cf.cf_requests().len(),
        cf_after_deploy,
        "重试保存不得重新请求 Cloudflare"
    );
    assert_eq!(worker.setup_count(), 1, "重试不得重新调用首次初始化");
    let connection = load_connection(&config_dir, &library_id).expect("应保存新连接");
    assert!(matches!(
        &connection,
        CloudConnectionConfig::SelfHosted { endpoint, .. } if endpoint == &worker.base_url()
    ));
    let new_account = secret_account_for(Edition::Dev, &library_id, &connection);
    assert_eq!(store.accounts(), vec![new_account.clone()]);
    assert_eq!(
        CloudSecret::from_store_str(&store.load(&new_account).unwrap().unwrap()).unwrap(),
        CloudSecret::self_hosted(worker.connection_key())
    );
    assert_eq!(store.load(&old_account).unwrap(), None, "旧凭据应被替换");
    assert!(!deploy_checkpoint_path(&config_dir, &library_id).exists());
    assert!(
        worker.head().is_none(),
        "重试保存只保存连接，不在保存事务内执行同步"
    );
    assert_state_has_no_failure(&config_dir, &library_id);
    let second_msgs = buf.take_all();
    assert_no_secrets_in_msgs(
        &second_msgs,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
            "qk_old_example_key_1234",
        ],
    );
    assert_no_text_in_dir(
        &config_dir,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
            "qk_old_example_key_1234",
            "qk_",
        ],
    );
    scheduler.shutdown(Duration::from_millis(400));
}

#[test]
fn cloud_sync_deploy_pending_save_survives_restart_and_resumes_without_cloudflare() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let library_id = backend.info().id;
    let worker = worker_stub();
    let cf = cf_stub(&worker.base_url(), R2Mode::Available);
    let store = Arc::new(SelectiveFailStore::new());
    let pending_account = pending_secret_account_for(Edition::Dev, &library_id);
    store.set_allowed_account(Some(pending_account.clone()));
    store.set_fail_save(true);

    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let lib_target = target(&root, &library_id, 1);
    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: lib_target.clone(),
        token: API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    let (result, has_checkpoint, pending_save) = wait_finished(&buf, 1);
    let message = result.expect_err("连接凭据写入失败应返回人话错误");
    assert!(message.contains("保存云同步凭据失败"), "{message}");
    assert!(has_checkpoint);
    assert!(pending_save);
    let setup_token = cf.uploaded_setup_token().unwrap();
    for secret in [
        API_TOKEN,
        setup_token.as_str(),
        worker.connection_key().as_str(),
    ] {
        assert!(!message.contains(secret), "错误文案不得包含敏感值");
    }
    // 待保存密钥仅写入系统钥匙串临时条目；非密检查点在库外。
    assert_eq!(store.accounts(), vec![pending_account.clone()]);
    let pending_raw = store
        .load(&pending_account)
        .unwrap()
        .expect("待保存项应写入钥匙串临时条目");
    assert!(pending_raw.contains(&worker.connection_key()));
    assert!(!pending_raw.contains(API_TOKEN), "待保存项不得包含 API 令牌");
    let checkpoint = load_deploy_checkpoint(&config_dir, &library_id).expect("保存失败后检查点仍在");
    assert!(checkpoint.setup_done);
    assert_eq!(
        checkpoint.worker_url.as_deref(),
        Some(worker.base_url().as_str())
    );
    assert!(!connection_path(&config_dir, &library_id).exists());
    assert!(!SyncPaths::for_library(&config_dir, &library_id).state_path().exists());
    assert_eq!(worker.setup_count(), 1);
    let cf_after_deploy = cf.cf_requests().len();
    let first_msgs = buf.take_all();
    assert_no_secrets_in_msgs(
        &first_msgs,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
        ],
    );
    assert_no_text_in_dir(
        &config_dir,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
            "qk_",
        ],
    );
    assert_no_text_in_dir(
        &root,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
            "qk_",
        ],
    );

    // 模拟进程重启：内存会话丢失，仅剩钥匙串待保存项与检查点。
    scheduler.shutdown(Duration::from_millis(400));
    let (mut restarted, buf2) = start_scheduler(config_dir.clone(), store.clone());
    restarted.submit(CloudSyncJob::CloudSyncDeployLoad {
        target: lib_target.clone(),
    });
    let (loaded_checkpoint, loaded_pending) = wait_checkpoint(&buf2, 1);
    assert!(loaded_pending, "重启后应从钥匙串找回待保存结果");
    let loaded_checkpoint = loaded_checkpoint.expect("重启后检查点仍在");
    assert!(loaded_checkpoint.setup_done);
    assert_eq!(
        loaded_checkpoint.worker_url.as_deref(),
        Some(worker.base_url().as_str())
    );

    // 重启后不输入令牌，继续部署只重跑保存事务，不重新请求 Cloudflare/setup。
    store.set_fail_save(false);
    restarted.submit(CloudSyncJob::CloudSyncDeployResume {
        target: lib_target.clone(),
        token: None,
        api_base_override: Some(cf.base_url()),
    });
    let (result2, has_checkpoint2, pending_save2) = wait_finished(&buf2, 1);
    let info = result2.expect("重启后续跑保存应成功");
    assert!(!has_checkpoint2);
    assert!(!pending_save2);
    assert_eq!(info.worker_url, worker.base_url());
    assert_eq!(info.storage, "r2");
    assert_eq!(
        cf.cf_requests().len(),
        cf_after_deploy,
        "续跑保存不得重新请求 Cloudflare"
    );
    assert_eq!(worker.setup_count(), 1, "续跑保存不得重新初始化服务");
    let connection = load_connection(&config_dir, &library_id).expect("连接应已保存");
    assert!(matches!(
        &connection,
        CloudConnectionConfig::SelfHosted { endpoint, .. } if endpoint == &worker.base_url()
    ));
    let new_account = secret_account_for(Edition::Dev, &library_id, &connection);
    assert_eq!(
        store.accounts(),
        vec![new_account.clone()],
        "待保存临时条目与旧凭据应被清理"
    );
    assert_eq!(store.load(&pending_account).unwrap(), None);
    assert_eq!(
        CloudSecret::from_store_str(&store.load(&new_account).unwrap().unwrap()).unwrap(),
        CloudSecret::self_hosted(worker.connection_key())
    );
    assert!(!deploy_checkpoint_path(&config_dir, &library_id).exists());
    assert!(
        worker.head().is_none(),
        "重启续跑保存只保存连接，不在保存事务内执行同步"
    );
    assert_state_has_no_failure(&config_dir, &library_id);
    let second_msgs = buf2.take_all();
    assert_no_secrets_in_msgs(
        &second_msgs,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
        ],
    );
    assert_no_text_in_dir(
        &config_dir,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
            "qk_",
        ],
    );
    restarted.shutdown(Duration::from_millis(400));
}

#[test]
fn cloud_sync_deploy_missing_pending_after_restart_reports_already_initialized_without_cloudflare() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let library_id = backend.info().id;
    let worker = worker_stub();
    let cf = cf_stub(&worker.base_url(), R2Mode::Available);
    let store = Arc::new(SelectiveFailStore::new());
    let pending_account = pending_secret_account_for(Edition::Dev, &library_id);
    store.set_allowed_account(Some(pending_account.clone()));
    store.set_fail_save(true);

    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let lib_target = target(&root, &library_id, 1);
    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: lib_target.clone(),
        token: API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    let (result, has_checkpoint, pending_save) = wait_finished(&buf, 1);
    assert!(result.is_err());
    assert!(has_checkpoint && pending_save);
    let setup_token = cf.uploaded_setup_token().unwrap();
    assert_eq!(store.load(&pending_account).unwrap().is_some(), true);
    assert_eq!(worker.setup_count(), 1);
    let cf_after_deploy = cf.cf_requests().len();
    assert_no_secrets_in_msgs(
        &buf.take_all(),
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
        ],
    );

    // 模拟重启且钥匙串待保存项未能找回（丢失/被清理）：检查点仍标记已完成初始化。
    scheduler.shutdown(Duration::from_millis(400));
    store.set_allowed_account(None);
    store.set_fail_save(false);
    store.delete(&pending_account).unwrap();
    let (mut restarted, buf2) = start_scheduler(config_dir.clone(), store.clone());
    restarted.submit(CloudSyncJob::CloudSyncDeployResume {
        target: lib_target.clone(),
        token: Some(API_TOKEN.to_string()),
        api_base_override: Some(cf.base_url()),
    });
    let (result2, has_checkpoint2, pending_save2) = wait_finished(&buf2, 1);
    let message = result2.expect_err("已初始化且无待保存密钥时应提示人话");
    assert_eq!(message, DEPLOY_ALREADY_INITIALIZED_MESSAGE);
    assert!(has_checkpoint2);
    assert!(!pending_save2);
    assert_eq!(
        cf.cf_requests().len(),
        cf_after_deploy,
        "不得再请求 Cloudflare 命中 409 already_initialized"
    );
    assert_eq!(worker.setup_count(), 1);
    assert!(!connection_path(&config_dir, &library_id).exists());
    let checkpoint = load_deploy_checkpoint(&config_dir, &library_id).expect("检查点仍保留");
    assert!(checkpoint.setup_done);
    let msgs = buf2.take_all();
    assert_no_secrets_in_msgs(
        &msgs,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
        ],
    );
    assert_no_text_in_dir(
        &config_dir,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
            "qk_",
        ],
    );
    restarted.submit(CloudSyncJob::CloudSyncDeployLoad {
        target: lib_target.clone(),
    });
    let (loaded, pending) = wait_checkpoint(&buf2, 1);
    assert!(loaded.is_some());
    assert!(!pending);
    restarted.shutdown(Duration::from_millis(400));
}

#[test]
fn cloud_sync_deploy_cancel_cleans_pending_key_and_checkpoint_after_save_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let library_id = backend.info().id;
    let worker = worker_stub();
    let cf = cf_stub(&worker.base_url(), R2Mode::Available);
    let store = Arc::new(SelectiveFailStore::new());

    let old_config = CloudConnectionConfig::new_self_hosted("旧自部署", "https://old.example.com");
    save_connection(&config_dir, &library_id, &old_config).unwrap();
    let old_account = secret_account_for(Edition::Dev, &library_id, &old_config);
    let old_secret = CloudSecret::self_hosted("qk_old_cleanup_example");
    store
        .save(&old_account, &old_secret.to_store_string().unwrap())
        .unwrap();
    let pending_account = pending_secret_account_for(Edition::Dev, &library_id);
    store.set_allowed_account(Some(pending_account.clone()));
    store.set_fail_save(true);

    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let lib_target = target(&root, &library_id, 1);
    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: lib_target.clone(),
        token: API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    let (result, has_checkpoint, pending_save) = wait_finished(&buf, 1);
    assert!(result.is_err());
    assert!(has_checkpoint && pending_save);
    let setup_token = cf.uploaded_setup_token().unwrap();
    assert!(store.load(&pending_account).unwrap().is_some());
    assert!(deploy_checkpoint_path(&config_dir, &library_id).exists());

    // 用户取消：清理待保存密钥临时条目与检查点，不触碰已有连接/凭据。
    scheduler.submit(CloudSyncJob::CloudSyncDeployCancel {
        target: lib_target.clone(),
    });
    assert_eq!(store.load(&pending_account).unwrap(), None);
    assert!(!deploy_checkpoint_path(&config_dir, &library_id).exists());
    assert_eq!(
        load_connection(&config_dir, &library_id),
        Some(old_config.clone())
    );
    assert!(store.load(&old_account).unwrap().is_some());
    assert_eq!(store.accounts(), vec![old_account.clone()]);
    let cf_after_deploy = cf.cf_requests().len();
    assert_eq!(worker.setup_count(), 1);
    assert_eq!(cf.cf_requests().len(), cf_after_deploy);
    let msgs = buf.take_all();
    assert_no_secrets_in_msgs(
        &msgs,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
            "qk_old_cleanup_example",
        ],
    );
    assert_no_text_in_dir(
        &config_dir,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
            "qk_old_cleanup_example",
            "qk_",
        ],
    );
    scheduler.submit(CloudSyncJob::CloudSyncDeployLoad {
        target: lib_target.clone(),
    });
    let (loaded, pending) = wait_checkpoint(&buf, 1);
    assert!(loaded.is_none());
    assert!(!pending);
    scheduler.shutdown(Duration::from_millis(400));
}

#[test]
fn cloud_sync_deploy_exit_keeps_pending_and_restart_resumes_save_without_cloudflare() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let library_id = backend.info().id;
    let worker = worker_stub();
    let cf = cf_stub(&worker.base_url(), R2Mode::Available);
    let store = Arc::new(SelectiveFailStore::new());
    let pending_account = pending_secret_account_for(Edition::Dev, &library_id);
    store.set_allowed_account(Some(pending_account.clone()));
    store.set_fail_save(true);

    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let lib_target = target(&root, &library_id, 1);
    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: lib_target.clone(),
        token: API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    let (result, has_checkpoint, pending_save) = wait_finished(&buf, 1);
    let message = result.expect_err("连接凭据写入失败应返回人话错误");
    assert!(has_checkpoint && pending_save);
    let setup_token = cf.uploaded_setup_token().unwrap();
    for secret in [
        API_TOKEN,
        setup_token.as_str(),
        worker.connection_key().as_str(),
    ] {
        assert!(!message.contains(secret), "错误文案不得包含敏感值");
    }
    assert!(store.load(&pending_account).unwrap().is_some());
    assert!(deploy_checkpoint_path(&config_dir, &library_id).exists());
    let cf_after_deploy = cf.cf_requests().len();
    assert_eq!(worker.setup_count(), 1);

    // 正常退出（CloudSyncStop）只清内存令牌/运行时控制，不删除恢复源。
    scheduler.submit(CloudSyncJob::CloudSyncStop {
        target: lib_target.clone(),
    });
    assert!(
        store.load(&pending_account).unwrap().is_some(),
        "正常退出不得删除待保存钥匙串临时条目"
    );
    assert!(
        deploy_checkpoint_path(&config_dir, &library_id).exists(),
        "正常退出不得删除检查点"
    );
    assert!(!connection_path(&config_dir, &library_id).exists());
    assert_eq!(store.accounts(), vec![pending_account.clone()]);
    let first_msgs = buf.take_all();
    assert_no_secrets_in_msgs(
        &first_msgs,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
        ],
    );
    assert_no_text_in_dir(
        &config_dir,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
            "qk_",
        ],
    );

    // 重开：Load 恢复待保存态，空令牌仅重跑保存事务并成功连接，无 Cloudflare 请求。
    let (mut reopened, buf2) = start_scheduler(config_dir.clone(), store.clone());
    reopened.submit(CloudSyncJob::CloudSyncDeployLoad {
        target: lib_target.clone(),
    });
    let (loaded_checkpoint, loaded_pending) = wait_checkpoint(&buf2, 1);
    assert!(loaded_pending, "正常退出重开后应能找回待保存结果");
    let loaded_checkpoint = loaded_checkpoint.expect("正常退出重开后检查点仍在");
    assert!(loaded_checkpoint.setup_done);
    assert_eq!(
        loaded_checkpoint.worker_url.as_deref(),
        Some(worker.base_url().as_str())
    );
    store.set_fail_save(false);
    reopened.submit(CloudSyncJob::CloudSyncDeployResume {
        target: lib_target.clone(),
        token: None,
        api_base_override: Some(cf.base_url()),
    });
    let (result2, has_checkpoint2, pending_save2) = wait_finished(&buf2, 1);
    let info = result2.expect("正常退出重开后重试保存应成功");
    assert!(!has_checkpoint2);
    assert!(!pending_save2);
    assert_eq!(info.worker_url, worker.base_url());
    assert_eq!(info.storage, "r2");
    assert_eq!(
        cf.cf_requests().len(),
        cf_after_deploy,
        "重开续跑保存不得重新请求 Cloudflare"
    );
    assert_eq!(worker.setup_count(), 1);
    let connection = load_connection(&config_dir, &library_id).expect("连接应已保存");
    let new_account = secret_account_for(Edition::Dev, &library_id, &connection);
    assert_eq!(store.accounts(), vec![new_account.clone()]);
    assert_eq!(store.load(&pending_account).unwrap(), None);
    assert_eq!(
        CloudSecret::from_store_str(&store.load(&new_account).unwrap().unwrap()).unwrap(),
        CloudSecret::self_hosted(worker.connection_key())
    );
    assert!(!deploy_checkpoint_path(&config_dir, &library_id).exists());
    assert!(
        worker.head().is_none(),
        "重开续跑保存只保存连接，不在保存事务内执行同步"
    );
    assert_state_has_no_failure(&config_dir, &library_id);
    let second_msgs = buf2.take_all();
    assert_no_secrets_in_msgs(
        &second_msgs,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
        ],
    );
    assert_no_text_in_dir(
        &config_dir,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
            "qk_",
        ],
    );
    reopened.shutdown(Duration::from_millis(400));
}

#[test]
fn cloud_sync_deploy_switch_keeps_pending_and_checkpoint_for_original_library() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("lib_a");
    let root_b = tmp.path().join("lib_b");
    let config_dir = tmp.path().join("config");
    let backend_a = Fullfold::open(&root_a).unwrap();
    let backend_b = Fullfold::open(&root_b).unwrap();
    let library_a = backend_a.info().id;
    let library_b = backend_b.info().id;
    let worker = worker_stub();
    let cf = cf_stub(&worker.base_url(), R2Mode::Available);
    let store = Arc::new(SelectiveFailStore::new());
    let pending_a = pending_secret_account_for(Edition::Dev, &library_a);
    store.set_allowed_account(Some(pending_a.clone()));
    store.set_fail_save(true);

    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let target_a = target(&root_a, &library_a, 1);
    let target_b = target(&root_b, &library_b, 2);
    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: target_a.clone(),
        token: API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    let (result, has_checkpoint, pending_save) = wait_finished(&buf, 1);
    assert!(result.is_err());
    assert!(has_checkpoint && pending_save);
    let setup_token = cf.uploaded_setup_token().unwrap();
    let cf_after_deploy = cf.cf_requests().len();
    assert!(store.load(&pending_a).unwrap().is_some());
    assert!(deploy_checkpoint_path(&config_dir, &library_a).exists());
    assert!(!deploy_checkpoint_path(&config_dir, &library_b).exists());

    // 切到 B 库：只清内存令牌/控制，旧库 pending 钥匙串项与检查点保留。
    scheduler.submit(CloudSyncJob::CloudSyncRefresh {
        target: target_b.clone(),
    });
    let snapshot_b = wait_snapshot(&buf, 2);
    assert!(!snapshot_b.snapshot.syncing);
    assert!(store.load(&pending_a).unwrap().is_some());
    assert!(deploy_checkpoint_path(&config_dir, &library_a).exists());
    assert!(!deploy_checkpoint_path(&config_dir, &library_b).exists());
    assert!(!connection_path(&config_dir, &library_a).exists());
    assert!(!connection_path(&config_dir, &library_b).exists());
    let pending_b = pending_secret_account_for(Edition::Dev, &library_b);
    assert_eq!(store.load(&pending_b).unwrap(), None);
    scheduler.submit(CloudSyncJob::CloudSyncDeployLoad {
        target: target_b.clone(),
    });
    let (loaded_b_checkpoint, loaded_b_pending) = wait_checkpoint(&buf, 2);
    assert!(
        loaded_b_checkpoint.is_none(),
        "B 库 Load 不得读到 A 库检查点"
    );
    assert!(!loaded_b_pending, "B 库不应看到 A 库的待保存项");

    // 切回 A 库：Load 仍可恢复待保存结果并只重跑保存，无 Cloudflare 请求。
    scheduler.submit(CloudSyncJob::CloudSyncDeployLoad {
        target: target_a.clone(),
    });
    let (loaded_checkpoint, loaded_pending) = wait_checkpoint(&buf, 1);
    assert!(loaded_pending, "切回原库应能找回待保存结果");
    let loaded_checkpoint = loaded_checkpoint.expect("切回原库检查点仍在");
    assert!(loaded_checkpoint.setup_done);
    store.set_fail_save(false);
    scheduler.submit(CloudSyncJob::CloudSyncDeployResume {
        target: target_a.clone(),
        token: None,
        api_base_override: Some(cf.base_url()),
    });
    let (result2, has_checkpoint2, pending_save2) = wait_finished(&buf, 1);
    let info = result2.expect("切回原库重试保存应成功");
    assert!(!has_checkpoint2);
    assert!(!pending_save2);
    assert_eq!(info.worker_url, worker.base_url());
    assert_eq!(info.storage, "r2");
    assert_eq!(
        cf.cf_requests().len(),
        cf_after_deploy,
        "切回原库重跑保存不得重新请求 Cloudflare"
    );
    assert_eq!(worker.setup_count(), 1);
    let connection = load_connection(&config_dir, &library_a).expect("A 库连接应已保存");
    assert!(matches!(
        &connection,
        CloudConnectionConfig::SelfHosted { endpoint, .. } if endpoint == &worker.base_url()
    ));
    let new_account = secret_account_for(Edition::Dev, &library_a, &connection);
    assert_eq!(store.accounts(), vec![new_account.clone()]);
    assert_eq!(store.load(&pending_a).unwrap(), None);
    assert!(!deploy_checkpoint_path(&config_dir, &library_a).exists());
    assert!(!deploy_checkpoint_path(&config_dir, &library_b).exists());
    assert!(!connection_path(&config_dir, &library_b).exists());
    assert!(
        worker.head().is_none(),
        "切回原库续跑保存只保存连接，不在保存事务内执行同步"
    );
    assert_state_has_no_failure(&config_dir, &library_a);
    let msgs = buf.take_all();
    assert_no_secrets_in_msgs(
        &msgs,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
        ],
    );
    assert_no_text_in_dir(
        &config_dir,
        &[
            API_TOKEN,
            setup_token.as_str(),
            worker.connection_key().as_str(),
            "qk_",
        ],
    );
    scheduler.shutdown(Duration::from_millis(400));
}

#[test]
fn cloud_sync_deploy_switch_keeps_checkpoint_after_network_failure_and_resumes() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("lib_a");
    let root_b = tmp.path().join("lib_b");
    let config_dir = tmp.path().join("config");
    let backend_a = Fullfold::open(&root_a).unwrap();
    let backend_b = Fullfold::open(&root_b).unwrap();
    let library_a = backend_a.info().id;
    let library_b = backend_b.info().id;
    let worker = worker_stub();
    let cf = cf_stub(&worker.base_url(), R2Mode::Available);
    let store = Arc::new(InMemorySecretStore::new());
    let put_path = format!(
        "/client/v4/accounts/acc-example-01/workers/scripts/{DEFAULT_WORKER_NAME}"
    );
    let enable_path = format!("{put_path}/subdomain");
    cf.push_drop_fault("POST", &enable_path);

    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let target_a = target(&root_a, &library_a, 1);
    let target_b = target(&root_b, &library_b, 2);
    scheduler.submit(CloudSyncJob::CloudSyncDeployStart {
        target: target_a.clone(),
        token: API_TOKEN.to_string(),
        api_base_override: Some(cf.base_url()),
        previous_checkpoint: None,
    });
    let (result, has_checkpoint, pending_save) = wait_finished(&buf, 1);
    assert_eq!(result.unwrap_err(), DEPLOY_INTERRUPTED_MESSAGE);
    assert!(has_checkpoint);
    assert!(!pending_save);
    let first_setup_token = cf.uploaded_setup_token().expect("首次上传应携带 SETUP_TOKEN");
    let checkpoint = load_deploy_checkpoint(&config_dir, &library_a).expect("网络失败应保留检查点");
    assert!(checkpoint.worker_uploaded);
    assert!(!checkpoint.setup_done);
    assert_eq!(worker.setup_count(), 0);

    // 网络失败后切库：检查点保留，原库仍可续跑。
    scheduler.submit(CloudSyncJob::CloudSyncRefresh {
        target: target_b.clone(),
    });
    let snapshot_b = wait_snapshot(&buf, 2);
    assert!(!snapshot_b.snapshot.syncing);
    assert!(load_deploy_checkpoint(&config_dir, &library_a).is_some());
    assert!(!deploy_checkpoint_path(&config_dir, &library_b).exists());
    assert!(!load_deploy_checkpoint(&config_dir, &library_b).is_some());
    assert!(!connection_path(&config_dir, &library_a).exists());
    assert!(!connection_path(&config_dir, &library_b).exists());

    scheduler.submit(CloudSyncJob::CloudSyncDeployLoad {
        target: target_a.clone(),
    });
    let (loaded_checkpoint, loaded_pending) = wait_checkpoint(&buf, 1);
    assert!(loaded_checkpoint.is_some(), "切回原库应保留可续跑检查点");
    assert!(!loaded_pending);
    scheduler.submit(CloudSyncJob::CloudSyncDeployResume {
        target: target_a.clone(),
        token: Some(API_TOKEN.to_string()),
        api_base_override: Some(cf.base_url()),
    });
    let (result2, has_checkpoint2, pending_save2) = wait_finished(&buf, 1);
    let info = result2.expect("切回原库续跑应成功");
    assert!(!has_checkpoint2);
    assert!(!pending_save2);
    assert_eq!(info.worker_url, worker.base_url());
    assert_eq!(worker.setup_count(), 1);
    let new_setup_token = cf.uploaded_setup_token().expect("续跑应上传新 SETUP_TOKEN");
    assert_ne!(new_setup_token, first_setup_token);
    let all_cf = cf.cf_requests();
    assert_eq!(
        count_requests(&all_cf, "POST", "/client/v4/accounts/acc-example-01/d1/database"),
        1,
        "切库后续跑不得重复创建 D1"
    );
    assert_eq!(
        count_requests(&all_cf, "POST", "/client/v4/accounts/acc-example-01/r2/buckets"),
        1,
        "切库后续跑不得重复创建 R2"
    );
    assert_eq!(
        count_requests(&all_cf, "POST", &format!("/client/v4/accounts/acc-example-01/d1/database/d1-uuid-example-0001/query")),
        4,
        "切库后续跑不得重放迁移"
    );
    assert_eq!(count_requests(&all_cf, "PUT", &put_path), 2);
    assert_eq!(count_requests(&all_cf, "POST", &enable_path), 2);
    let connection = load_connection(&config_dir, &library_a).expect("A 库连接应已保存");
    let account = secret_account_for(Edition::Dev, &library_a, &connection);
    assert_eq!(
        CloudSecret::from_store_str(&store.load(&account).unwrap().unwrap()).unwrap(),
        CloudSecret::self_hosted(worker.connection_key())
    );
    assert!(!deploy_checkpoint_path(&config_dir, &library_a).exists());
    assert!(!deploy_checkpoint_path(&config_dir, &library_b).exists());
    assert!(!connection_path(&config_dir, &library_b).exists());
    assert_state_has_no_failure(&config_dir, &library_a);
    let msgs = buf.take_all();
    assert_no_secrets_in_msgs(
        &msgs,
        &[
            API_TOKEN,
            first_setup_token.as_str(),
            new_setup_token.as_str(),
            worker.connection_key().as_str(),
        ],
    );
    assert_no_text_in_dir(
        &config_dir,
        &[
            API_TOKEN,
            first_setup_token.as_str(),
            new_setup_token.as_str(),
            worker.connection_key().as_str(),
            "qk_",
        ],
    );
    scheduler.shutdown(Duration::from_millis(400));
}

// 防止未使用导入告警（骨架 helper 与新类型显式引用）。
#[test]
fn cloud_sync_deploy_checkpoint_helpers_roundtrip_and_corrupt_tolerance() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("config");
    let library_id = "lib-example";
    assert_eq!(load_deploy_checkpoint(&config_dir, library_id), None);
    let checkpoint = DeployCheckpoint {
        v: 1,
        account_id: Some("acc-example".to_string()),
        subdomain: Some("fullfold-sync-example".to_string()),
        d1_database_id: Some("d1-uuid-example".to_string()),
        r2_bucket: Some(DEFAULT_R2_BUCKET_NAME.to_string()),
        updated_ms: 42,
        ..Default::default()
    };
    save_deploy_checkpoint(&config_dir, library_id, &checkpoint).unwrap();
    assert_eq!(
        load_deploy_checkpoint(&config_dir, library_id),
        Some(checkpoint.clone())
    );
    let path = deploy_checkpoint_path(&config_dir, library_id);
    assert!(path.is_file());
    assert_eq!(
        path,
        SyncPaths::for_library(&config_dir, library_id)
            .library_dir()
            .join("deploy-checkpoint.json")
    );
    // 按图库隔离：其它库读不到本库检查点。
    assert_eq!(load_deploy_checkpoint(&config_dir, "lib-other"), None);
    assert_no_text_in_dir(&config_dir, &["qk_", "cf-token"]);
    // 损坏或版本不符：容错返回 None，可重新开始。
    fs::write(&path, b"{not-json").unwrap();
    assert_eq!(load_deploy_checkpoint(&config_dir, library_id), None);
    let bad_version = DeployCheckpoint {
        v: 2,
        ..checkpoint.clone()
    };
    save_deploy_checkpoint(&config_dir, library_id, &bad_version).unwrap();
    assert_eq!(load_deploy_checkpoint(&config_dir, library_id), None);
    delete_deploy_checkpoint(&config_dir, library_id).unwrap();
    assert!(!path.exists());
    delete_deploy_checkpoint(&config_dir, library_id).unwrap();
    let _ = DEFAULT_D1_NAME;
}

#[test]
fn cloud_sync_deploy_checkpoint_is_isolated_per_library() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("lib_a");
    let root_b = tmp.path().join("lib_b");
    let config_dir = tmp.path().join("config");
    let backend_a = Fullfold::open(&root_a).unwrap();
    let backend_b = Fullfold::open(&root_b).unwrap();
    let library_a = backend_a.info().id;
    let library_b = backend_b.info().id;
    assert_ne!(library_a, library_b);
    let store = Arc::new(InMemorySecretStore::new());
    let checkpoint_a = DeployCheckpoint {
        v: 1,
        account_id: Some("acc-a-example".to_string()),
        worker_uploaded: true,
        updated_ms: 1,
        ..Default::default()
    };
    let checkpoint_b = DeployCheckpoint {
        v: 1,
        account_id: Some("acc-b-example".to_string()),
        worker_uploaded: true,
        updated_ms: 2,
        ..Default::default()
    };
    save_deploy_checkpoint(&config_dir, &library_a, &checkpoint_a).unwrap();
    assert_ne!(
        deploy_checkpoint_path(&config_dir, &library_a),
        deploy_checkpoint_path(&config_dir, &library_b)
    );
    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let target_a = target(&root_a, &library_a, 1);
    let target_b = target(&root_b, &library_b, 2);

    // A 库自身能恢复自己的检查点（并让调度器认同 A 库目标）。
    scheduler.submit(CloudSyncJob::CloudSyncDeployLoad {
        target: target_a.clone(),
    });
    let (loaded_a, pending_a) = wait_checkpoint(&buf, 1);
    assert_eq!(
        loaded_a.and_then(|checkpoint| checkpoint.account_id),
        Some("acc-a-example".to_string())
    );
    assert!(!pending_a);

    // A 库有待恢复检查点时，B 库 Load 不得看到。
    scheduler.submit(CloudSyncJob::CloudSyncDeployLoad {
        target: target_b.clone(),
    });
    let (loaded_b, pending_b) = wait_checkpoint(&buf, 2);
    assert!(loaded_b.is_none(), "B 库不得看到 A 库的检查点");
    assert!(!pending_b);

    // A 取消清理只删 A 的检查点，不删除 B 的检查点。
    save_deploy_checkpoint(&config_dir, &library_b, &checkpoint_b).unwrap();
    scheduler.submit(CloudSyncJob::CloudSyncDeployCancel {
        target: target_a.clone(),
    });
    assert!(!deploy_checkpoint_path(&config_dir, &library_a).exists());
    assert!(deploy_checkpoint_path(&config_dir, &library_b).exists());
    assert_eq!(
        load_deploy_checkpoint(&config_dir, &library_b)
            .and_then(|checkpoint| checkpoint.account_id),
        Some("acc-b-example".to_string())
    );

    // B 库 Load 只读自己的检查点。
    scheduler.submit(CloudSyncJob::CloudSyncDeployLoad {
        target: target_b.clone(),
    });
    let (loaded_b, pending_b) = wait_checkpoint(&buf, 2);
    assert_eq!(
        loaded_b.and_then(|checkpoint| checkpoint.account_id),
        Some("acc-b-example".to_string())
    );
    assert!(!pending_b);
    scheduler.shutdown(Duration::from_millis(400));
}
