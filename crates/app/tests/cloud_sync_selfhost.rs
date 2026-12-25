//! M4b2a 自部署服务端接入回归：真实 `SelfHostedRemote` 工厂、健康/配对/初始化/
//! 生成配对码 bg 接口、连接保存与断开、状态脱敏与双机同步。
//!
//! 所有用例只连接 `127.0.0.1` 临时端口与临时图库/配置目录；密钥/令牌/配对码均为
//! 测试内生成的占位值，不读写真实凭据或用户图库。

#![cfg(not(target_family = "wasm"))]

#[path = "support/selfhost_stub.rs"]
mod selfhost_stub;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use fullfold_app::bg::cloud_sync::{
    build_remote, classify_remote_error, connection_path, default_remote_factory, derive_status,
    disconnect, load_connection, save_connection_and_sync, secret_account_for, secret_key_hint,
    selfhost_health, selfhost_pair, selfhost_setup, selfhost_unavailable_msg, start_sync, sync_now,
    test_connection, CloudBackendKind, CloudConnectionConfig, CloudContextFactory,
    CloudFailureKind, CloudLibraryTarget, CloudMsgSink, CloudScheduler, CloudSecret,
    CloudStatusInput, CloudSyncContext, CloudSyncOutcomeKind, CloudSyncState, CloudSyncStatus,
    CloudSyncTrigger, PairingCodeView, RevealedConnectionKey,
};
use fullfold_app::bg::cloud_sync_msgs::{CloudSyncJob, CloudSyncMsg};
use fullfold_app::bg::Msg;
use fullfold_app::platform::secrets::{InMemorySecretStore, SecretStore};
use fullfold_core::config::edition::Edition;
use fullfold_core::sync::{
    Commit, HealthInfo, MemoryRemote, ObjectKey, PairingCode, RemoteError, RemoteErrorKind,
    Snapshot, SnapshotOptions, SyncBackend, SyncEngine, SyncOutcomeStatus, SyncRemote, Tree,
    SELFHOST_PROTOCOL,
};
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Filter, Fullfold, Sort,
};
use selfhost_stub::{Stub, StubConfig};

const NOW: i64 = 1_800_000_000_000;
const BASE_TEXT: &str = "P1\n\nP2\n\nP3\n\nP4\n";
const WAIT: Duration = Duration::from_secs(5);

// ---------------------------------------------------------------- 测试辅助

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
        CloudScheduler::new(factory, sink).with_shutdown_wait(Duration::from_millis(500));
    (scheduler, buf)
}

fn target(root: &Path, library_id: &str, library_gen: u64) -> CloudLibraryTarget {
    CloudLibraryTarget {
        library_gen,
        root: root.to_path_buf(),
        library_id: library_id.to_string(),
    }
}

fn wait_health(buf: &SinkBuf) -> Result<HealthInfo, String> {
    match buf
        .wait_remove(
            |msg| {
                matches!(
                    msg,
                    Msg::CloudSync(CloudSyncMsg::CloudSyncSelfHostedHealth { .. })
                )
            },
            WAIT,
        )
        .expect("等待健康检查回包")
    {
        Msg::CloudSync(CloudSyncMsg::CloudSyncSelfHostedHealth { result, .. }) => result,
        _ => unreachable!(),
    }
}

fn wait_pair(buf: &SinkBuf) -> Result<String, String> {
    match buf
        .wait_remove(
            |msg| {
                matches!(
                    msg,
                    Msg::CloudSync(CloudSyncMsg::CloudSyncSelfHostedPair { .. })
                )
            },
            WAIT,
        )
        .expect("等待配对回包")
    {
        Msg::CloudSync(CloudSyncMsg::CloudSyncSelfHostedPair { result, .. }) => result,
        _ => unreachable!(),
    }
}

fn wait_setup(buf: &SinkBuf) -> Result<String, String> {
    match buf
        .wait_remove(
            |msg| {
                matches!(
                    msg,
                    Msg::CloudSync(CloudSyncMsg::CloudSyncSelfHostedSetup { .. })
                )
            },
            WAIT,
        )
        .expect("等待初始化回包")
    {
        Msg::CloudSync(CloudSyncMsg::CloudSyncSelfHostedSetup { result, .. }) => result,
        _ => unreachable!(),
    }
}

fn wait_pairing_code(buf: &SinkBuf) -> Result<PairingCode, String> {
    match buf
        .wait_remove(
            |msg| {
                matches!(
                    msg,
                    Msg::CloudSync(CloudSyncMsg::CloudSyncCreatePairingCode { .. })
                )
            },
            WAIT,
        )
        .expect("等待配对码回包")
    {
        Msg::CloudSync(CloudSyncMsg::CloudSyncCreatePairingCode { result, .. }) => result,
        _ => unreachable!(),
    }
}

fn wait_reveal(buf: &SinkBuf) -> Result<String, String> {
    match buf
        .wait_remove(
            |msg| {
                matches!(
                    msg,
                    Msg::CloudSync(CloudSyncMsg::CloudSyncRevealConnectionKey { .. })
                )
            },
            WAIT,
        )
        .expect("等待揭示密钥回包")
    {
        Msg::CloudSync(CloudSyncMsg::CloudSyncRevealConnectionKey { result, .. }) => result,
        _ => unreachable!(),
    }
}

fn wait_test_result(buf: &SinkBuf) -> Result<String, String> {
    match buf
        .wait_remove(
            |msg| matches!(msg, Msg::CloudSync(CloudSyncMsg::CloudSyncTestResult { .. })),
            WAIT,
        )
        .expect("等待连接测试回包")
    {
        Msg::CloudSync(CloudSyncMsg::CloudSyncTestResult { result, .. }) => result,
        _ => unreachable!(),
    }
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
    let report = backend
        .save_capture(&payload, &mut |_| {})
        .expect("捕获文章");
    assert!(report.failed.is_empty(), "捕获失败：{:?}", report.failed);
    report.items[0].clone()
}

fn edit_library_file(root: &Path, extra_key: &str, extra_value: serde_json::Value) {
    let path = root.join(".fullfold").join("library.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("读取 library.json")).unwrap();
    value
        .as_object_mut()
        .unwrap()
        .insert(extra_key.to_string(), extra_value);
    fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
}

fn find_item_dirs(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == ".fullfold" || name == "cache" || name == "staging" {
            continue;
        }
        if path.join("item.json").is_file() {
            out.push(path.clone());
        }
        find_item_dirs(&path, out);
    }
}

fn item_dir(root: &Path, id: &str) -> PathBuf {
    let mut dirs = Vec::new();
    find_item_dirs(root, &mut dirs);
    for dir in dirs {
        if let Ok(bytes) = fs::read(dir.join("item.json"))
            && let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes)
            && value.get("id").and_then(|item| item.as_str()) == Some(id)
        {
            return dir;
        }
    }
    panic!("找不到条目目录 {id}");
}

fn clone_library_shell(from: &Path, to: &Path) {
    fs::create_dir_all(to.join(".fullfold")).unwrap();
    fs::copy(
        from.join(".fullfold").join("library.json"),
        to.join(".fullfold").join("library.json"),
    )
    .unwrap();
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
    let mut files = Vec::new();
    collect_files(dir, &mut files);
    for path in files {
        let bytes = fs::read(&path).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        for needle in needles {
            assert!(
                !text.contains(needle),
                "{} 不应包含敏感串「{needle}」",
                path.display()
            );
        }
    }
}

fn closed_base_url() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    drop(listener);
    format!("http://{addr}")
}

fn last4_tail(key: &str) -> String {
    key.chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

// ---------------------------------------------------------------- 1. 工厂 / 连接测试 / 健康

#[test]
fn cloud_sync_selfhost_factory_test_connection_and_health() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let library_id = backend.info().id;
    let store: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());
    let ctx = CloudSyncContext::new(
        root.clone(),
        config_dir.clone(),
        library_id.clone(),
        1,
        Edition::Dev,
        "测试设备",
        store.clone(),
        default_remote_factory(),
    );

    let stub = Stub::start(StubConfig::default());
    let base = stub.base_url();
    let key = stub.connection_key();
    let config = CloudConnectionConfig::new_self_hosted("自部署", format!("{base}/"));
    let secret = CloudSecret::self_hosted(key.clone());

    // 真实 SelfHostedRemote 工厂：测试连接成功。
    assert_eq!(
        test_connection(&ctx, &config, &secret).unwrap(),
        "连接成功，可以开始同步了。"
    );

    // 错误连接密钥 → SelfHosted Auth 人话，不泄露任何密钥。
    let wrong_key = "qk_wrong_key_example_0000";
    let wrong = CloudSecret::self_hosted(wrong_key);
    let err = test_connection(&ctx, &config, &wrong).unwrap_err();
    assert_eq!(err, "连接密钥无效，请重新复制。");
    assert!(!err.contains(&key) && !err.contains(wrong_key));

    // 协议/服务不匹配 → 人话协议错误。
    stub.set_protocol("fullfold-sync/2");
    let err = test_connection(&ctx, &config, &secret).unwrap_err();
    assert!(err.contains("服务器响应异常"), "{err}");
    assert!(err.contains("fullfold-sync/2"), "{err}");
    stub.set_protocol(SELFHOST_PROTOCOL);
    stub.set_service("other-service");
    let err = test_connection(&ctx, &config, &secret).unwrap_err();
    assert!(err.contains("服务器响应异常"), "{err}");
    stub.set_service("fullfold-cloud-sync");

    // 本地配置校验：查询参数/空白字符拒绝；合法地址归一化去尾 `/`。
    let bad = CloudConnectionConfig::new_self_hosted("自部署", format!("{base}/?x=1"));
    assert!(bad.validate().is_err());
    let normalized = config.clone().normalized();
    assert!(matches!(&normalized, CloudConnectionConfig::SelfHosted { endpoint, .. } if endpoint == &base));
    assert_eq!(secret_key_hint(&secret), Some(format!("qk_••••{}", last4_tail(&key))));

    // 健康检查（函数 + 取消/不可用回包辅助）。
    assert_eq!(
        selfhost_health(&format!("{base}/")).unwrap(),
        HealthInfo {
            ok: true,
            service: "fullfold-cloud-sync".to_string(),
            protocol: SELFHOST_PROTOCOL.to_string(),
            storage: "do".to_string(),
        }
    );
    let closed = closed_base_url();
    assert_eq!(
        selfhost_health(&closed).unwrap_err(),
        "无法访问服务器，请检查地址。"
    );
    let unavailable_job = CloudSyncJob::CloudSyncSelfHostedHealth {
        target: target(&root, &library_id, 1),
        url: base.clone(),
    };
    let unavailable =
        selfhost_unavailable_msg(&unavailable_job, 9, "无法定位应用配置目录".to_string())
            .expect("应生成健康检查失败回包");
    assert!(matches!(
        unavailable,
        CloudSyncMsg::CloudSyncSelfHostedHealth { library_gen: 9, result: Err(_), .. }
    ));

    // 通过调度器走 Job/Msg：健康检查与 CloudSyncTest。
    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store);
    let lib_target = target(&root, &library_id, 1);
    scheduler.submit(CloudSyncJob::CloudSyncSelfHostedHealth {
        target: lib_target.clone(),
        url: base.clone(),
    });
    assert!(wait_health(&buf).unwrap().ok);
    scheduler.submit(CloudSyncJob::CloudSyncSelfHostedHealth {
        target: lib_target.clone(),
        url: format!("{base}/?x=1"),
    });
    let err = wait_health(&buf).unwrap_err();
    assert!(err.contains("查询参数"), "{err}");
    scheduler.submit(CloudSyncJob::CloudSyncSelfHostedHealth {
        target: lib_target.clone(),
        url: closed,
    });
    assert_eq!(
        wait_health(&buf).unwrap_err(),
        "无法访问服务器，请检查地址。"
    );

    scheduler.submit(CloudSyncJob::CloudSyncTest {
        target: lib_target.clone(),
        config: config.clone(),
        secret: secret.clone(),
    });
    assert_eq!(
        wait_test_result(&buf).unwrap(),
        "连接成功，可以开始同步了。"
    );
    scheduler.submit(CloudSyncJob::CloudSyncTest {
        target: lib_target,
        config,
        secret: wrong,
    });
    assert_eq!(
        wait_test_result(&buf).unwrap_err(),
        "连接密钥无效，请重新复制。"
    );
    scheduler.shutdown(Duration::from_millis(500));
    assert_no_text_in_dir(&config_dir, &[key.as_str(), "qp_", "example-setup-token"]);
}

// ---------------------------------------------------------------- 2. 初始化 / 配对 / 配对码

#[test]
fn cloud_sync_selfhost_setup_pair_and_messages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    let article_id = capture_article(&backend, "配对文章", BASE_TEXT);
    let library_id = backend.info().id;
    let store: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());

    let mut stub_config = StubConfig::default();
    stub_config.initialized = false;
    let setup_token = stub_config.setup_token.clone();
    let stub = Stub::start(stub_config);
    let base = stub.base_url();
    let key = stub.connection_key();

    let ctx = CloudSyncContext::new(
        root.clone(),
        config_dir.clone(),
        library_id.clone(),
        1,
        Edition::Dev,
        "测试设备",
        store.clone(),
        default_remote_factory(),
    );
    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let lib_target = target(&root, &library_id, 1);

    // 尚未连接时生成配对码明确失败。
    scheduler.submit(CloudSyncJob::CloudSyncCreatePairingCode {
        target: lib_target.clone(),
    });
    assert_eq!(
        wait_pairing_code(&buf).unwrap_err(),
        "尚未连接云同步。"
    );

    // 部署向导：错误令牌 / 正确初始化 / 已完成初始化。
    scheduler.submit(CloudSyncJob::CloudSyncSelfHostedSetup {
        target: lib_target.clone(),
        url: base.clone(),
        setup_token: "wrong-setup-token-value".to_string(),
    });
    let err = wait_setup(&buf).unwrap_err();
    assert_eq!(err, "部署令牌不正确，请核对后重试。");
    assert!(!err.contains("wrong-setup-token-value"));

    scheduler.submit(CloudSyncJob::CloudSyncSelfHostedSetup {
        target: lib_target.clone(),
        url: base.clone(),
        setup_token: setup_token.clone(),
    });
    assert_eq!(wait_setup(&buf).unwrap(), key);
    assert_no_text_in_dir(&config_dir, &[setup_token.as_str(), key.as_str()]);

    scheduler.submit(CloudSyncJob::CloudSyncSelfHostedSetup {
        target: lib_target.clone(),
        url: base.clone(),
        setup_token: setup_token.clone(),
    });
    let err = wait_setup(&buf).unwrap_err();
    assert_eq!(err, "服务器已完成初始化，请直接连接或使用配对码登录。");
    assert!(!err.contains(&setup_token));

    // setup_disabled 与本地配置/网络错误。
    let disabled_stub = Stub::start({
        let mut config = StubConfig::default();
        config.initialized = false;
        config.setup_disabled = true;
        config
    });
    let disabled_err = selfhost_setup(&disabled_stub.base_url(), &setup_token).unwrap_err();
    assert_eq!(disabled_err, "服务器未开启初始化功能，请确认部署配置。");
    let config_err = selfhost_setup("ftp://sync.example.com", &setup_token).unwrap_err();
    assert!(config_err.contains("http:// 或 https://"), "{config_err}");
    assert!(!config_err.contains(&setup_token));
    let network_err = selfhost_setup(&closed_base_url(), &setup_token).unwrap_err();
    assert_eq!(network_err, "无法访问服务器，请检查地址。");
    assert!(!network_err.contains(&setup_token));

    // 保存 SelfHosted 连接后生成配对码：仅内存返回，不落盘。
    let config = CloudConnectionConfig::new_self_hosted("自部署", format!("{base}/"));
    let secret = CloudSecret::self_hosted(key.clone());
    let _saved = save_connection_and_sync(&ctx, &config, &secret, false, NOW).unwrap();
    let saved = start_sync(&ctx, fullfold_core::sync::SyncScope::default(), NOW);
    assert!(saved.outcome.is_some());
    assert_eq!(
        saved.snapshot.key_hint.as_deref(),
        Some(format!("qk_••••{}", last4_tail(&key)).as_str())
    );
    assert_eq!(stub.head().expect("应上传首次提交").seq, 1);

    scheduler.submit(CloudSyncJob::CloudSyncCreatePairingCode {
        target: lib_target.clone(),
    });
    let pairing = wait_pairing_code(&buf).expect("生成配对码应成功");
    assert!(pairing.code.starts_with("qp_"));
    assert_eq!(pairing.expires_at_ms, 1_700_000_600_000);
    assert!(!format!("{pairing:?}").contains(&pairing.code));
    assert_no_text_in_dir(&config_dir, &[pairing.code.as_str()]);
    assert_no_text_in_dir(&root, &[pairing.code.as_str(), key.as_str(), "qk_"]);

    // 状态展示：保存最近配对码，Debug 脱敏，过期后 active 返回 None。
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some(library_id.clone()));
    let library_gen = state.library_gen;
    assert!(state.apply_update(saved.clone(), NOW));
    assert_eq!(state.connection.as_ref().map(|c| c.kind()), Some(CloudBackendKind::SelfHosted));
    assert!(state.apply_pairing_code(library_gen, Ok(pairing.clone())));
    assert_eq!(state.pairing_code.as_ref().map(|v| v.code.as_str()), Some(pairing.code.as_str()));
    assert!(state.active_pairing_code(pairing.expires_at_ms - 1).is_some());
    assert!(state.active_pairing_code(pairing.expires_at_ms).is_none());
    assert!(!format!("{state:?}").contains(&pairing.code));
    // 重新生成覆盖旧展示。
    let second_view = PairingCodeView {
        code: "qp_second_code".to_string(),
        expires_at_ms: pairing.expires_at_ms + 1,
    };
    state.pairing_code = Some(second_view);
    assert_eq!(
        state.pairing_code.as_ref().map(|v| v.code.as_str()),
        Some("qp_second_code")
    );

    // pair_invalid / 重放 / 过期 / 不可用 / 网络与本地配置错误。
    scheduler.submit(CloudSyncJob::CloudSyncSelfHostedPair {
        target: lib_target.clone(),
        url: base.clone(),
        pairing_code: "qp_unknown_code_000000000000".to_string(),
    });
    let err = wait_pair(&buf).unwrap_err();
    assert_eq!(err, "配对码无效或已使用，请在已连接的电脑上重新生成。");
    assert!(!err.contains(&key));

    scheduler.submit(CloudSyncJob::CloudSyncSelfHostedPair {
        target: lib_target.clone(),
        url: base.clone(),
        pairing_code: pairing.code.clone(),
    });
    assert_eq!(wait_pair(&buf).unwrap(), key);
    scheduler.submit(CloudSyncJob::CloudSyncSelfHostedPair {
        target: lib_target.clone(),
        url: base.clone(),
        pairing_code: pairing.code.clone(),
    });
    let err = wait_pair(&buf).unwrap_err();
    assert_eq!(err, "配对码无效或已使用，请在已连接的电脑上重新生成。");

    // 过期码：生成新码后推进服务端时钟。
    scheduler.submit(CloudSyncJob::CloudSyncCreatePairingCode {
        target: lib_target.clone(),
    });
    let expiring = wait_pairing_code(&buf).unwrap();
    stub.set_now(expiring.expires_at_ms + 1_000);
    scheduler.submit(CloudSyncJob::CloudSyncSelfHostedPair {
        target: lib_target.clone(),
        url: base.clone(),
        pairing_code: expiring.code.clone(),
    });
    let err = wait_pair(&buf).unwrap_err();
    assert_eq!(err, "配对码已过期，请在已连接的电脑上重新生成。");
    assert!(!err.contains(&expiring.code));

    // 用新时钟重新生成并配对成功（此后每码单次）。
    scheduler.submit(CloudSyncJob::CloudSyncCreatePairingCode {
        target: lib_target.clone(),
    });
    let fresh = wait_pairing_code(&buf).unwrap();
    stub.set_pair_unavailable(true);
    scheduler.submit(CloudSyncJob::CloudSyncSelfHostedPair {
        target: lib_target.clone(),
        url: base.clone(),
        pairing_code: fresh.code.clone(),
    });
    let err = wait_pair(&buf).unwrap_err();
    assert_eq!(err, "服务器暂时不可用（HTTP 503），请稍后重试。");
    stub.set_pair_unavailable(false);
    scheduler.submit(CloudSyncJob::CloudSyncSelfHostedPair {
        target: lib_target.clone(),
        url: base.clone(),
        pairing_code: fresh.code.clone(),
    });
    assert_eq!(wait_pair(&buf).unwrap(), key);
    assert_eq!(
        selfhost_pair(&closed_base_url(), "qp_unknown_code_000000000000").unwrap_err(),
        "无法访问服务器，请检查地址。"
    );
    assert!(selfhost_pair(&base, "   ").unwrap_err().contains("配对码不能为空"));

    // 显式揭示当前连接密钥：仅内存 + Debug 脱敏。
    scheduler.submit(CloudSyncJob::CloudSyncRevealConnectionKey {
        target: lib_target.clone(),
    });
    assert_eq!(wait_reveal(&buf).unwrap(), key);
    assert!(state.apply_reveal_connection_key(library_gen, Ok(key.clone())));
    let revealed = state.revealed_connection_key.as_ref().expect("应暂存明文");
    assert_eq!(revealed.as_str(), key);
    assert!(!format!("{revealed:?}").contains(&key));
    assert!(!format!("{state:?}").contains(&key));
    state.hide_revealed_connection_key();
    assert!(state.revealed_connection_key.is_none());

    // 普通刷新快照（连接与密钥摘要未变）不得清掉用户正在查看的明文；
    // 连接身份变化或断开时才清除。
    let refreshed = saved.clone();
    assert!(state.apply_reveal_connection_key(library_gen, Ok(key.clone())));
    assert!(state.apply_update(refreshed.clone(), NOW + 10));
    assert!(
        state.revealed_connection_key.is_some(),
        "普通刷新快照不应清除已揭示明文"
    );
    let mut switched = refreshed.clone();
    switched.snapshot.connection = Some(CloudConnectionConfig::new_self_hosted(
        "自部署",
        format!("{base}/"),
    ));
    assert!(state.apply_update(switched, NOW + 20));
    assert!(state.revealed_connection_key.is_none());

    // 当前文章已落远端对象；配对码/密钥/部署令牌均未写入配置或图库文件。
    assert!(item_dir(&root, &article_id).join("item.json").is_file());
    assert_no_text_in_dir(
        &config_dir,
        &[key.as_str(), "qk_", pairing.code.as_str(), fresh.code.as_str(), setup_token.as_str()],
    );
    assert_no_text_in_dir(
        &root,
        &[pairing.code.as_str(), fresh.code.as_str(), setup_token.as_str()],
    );
    scheduler.shutdown(Duration::from_millis(500));
}

// ---------------------------------------------------------------- 3. 保存 / 双机同步 / 断开

#[test]
fn cloud_sync_selfhost_save_sync_two_devices_and_disconnect() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("lib_a");
    let root_b = tmp.path().join("lib_b");
    let config_a = tmp.path().join("cfg_a");
    let config_b = tmp.path().join("cfg_b");
    let backend_a = Fullfold::open(&root_a).unwrap();
    let article_id = capture_article(&backend_a, "自部署同步文章", BASE_TEXT);
    let library_id = backend_a.info().id;

    let stub = Stub::start(StubConfig::default());
    let base = stub.base_url();
    let key = stub.connection_key();
    let config = CloudConnectionConfig::new_self_hosted("自部署", format!("{base}/"));
    let secret = CloudSecret::self_hosted(key.clone());
    let store_a: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());
    let ctx_a = CloudSyncContext::new(
        root_a.clone(),
        config_a.clone(),
        library_id.clone(),
        1,
        Edition::Dev,
        "设备A",
        store_a.clone(),
        default_remote_factory(),
    );

    // A 保存连接（地址去尾 `/` 归一化）并完成首次推送。
    let _saved = save_connection_and_sync(&ctx_a, &config, &secret, false, NOW).unwrap();
    let update_a = start_sync(&ctx_a, fullfold_core::sync::SyncScope::default(), NOW);
    let outcome_a = update_a.outcome.as_ref().expect("明确开始后应触发同步");
    assert_eq!(outcome_a.kind, CloudSyncOutcomeKind::Uploaded);
    assert_eq!(stub.head().expect("远端应有首次头部").seq, 1);
    let saved_connection = update_a.snapshot.connection.clone().expect("应保存连接");
    assert!(matches!(
        &saved_connection,
        CloudConnectionConfig::SelfHosted { endpoint, .. } if endpoint == &base
    ));
    assert_eq!(
        update_a.snapshot.key_hint.as_deref(),
        Some(format!("qk_••••{}", last4_tail(&key)).as_str())
    );
    assert!(!format!("{update_a:?}").contains(&key));

    // 连接配置与凭据分离：connection.json 不含任何密钥；系统凭据存储仅存 SelfHosted 载荷。
    let saved_path = connection_path(&config_a, &library_id);
    let raw = fs::read_to_string(&saved_path).unwrap();
    assert!(raw.contains(&base));
    assert!(!raw.contains(&key) && !raw.contains("qk_"));
    let account = secret_account_for(Edition::Dev, &library_id, &saved_connection);
    let stored = store_a
        .load(&account)
        .unwrap()
        .expect("密钥应写入系统凭据存储");
    assert_eq!(CloudSecret::from_store_str(&stored).unwrap(), secret);
    assert_no_text_in_dir(&config_a, &[key.as_str(), "qk_"]);
    assert_no_text_in_dir(&root_a, &[key.as_str(), "qk_"]);

    // 第二台设备：同库壳 + 同连接密钥接入，下载首个提交。
    clone_library_shell(&root_a, &root_b);
    let store_b: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());
    let ctx_b = CloudSyncContext::new(
        root_b.clone(),
        config_b.clone(),
        library_id.clone(),
        2,
        Edition::Dev,
        "设备B",
        store_b.clone(),
        default_remote_factory(),
    );
    let _saved_b =
        save_connection_and_sync(&ctx_b, &config, &secret, false, NOW + 100).unwrap();
    let update_b = start_sync(&ctx_b, fullfold_core::sync::SyncScope::default(), NOW + 100);
    let outcome_b = update_b.outcome.as_ref().expect("设备 B 明确开始后应同步");
    assert!(
        matches!(
            outcome_b.kind,
            CloudSyncOutcomeKind::Downloaded | CloudSyncOutcomeKind::Merged
        ),
        "设备 B 应下载或合并远端提交，实际 {:?}",
        outcome_b.kind
    );
    let head_seq_after_b = stub.head().expect("远端应保留接入后的头部").seq;
    assert!(head_seq_after_b >= 1);
    assert_eq!(
        fs::read(item_dir(&root_b, &article_id).join("files/content.md")).unwrap(),
        BASE_TEXT.as_bytes()
    );
    {
        let backend_b = Fullfold::open(&root_b).unwrap();
        let page = backend_b
            .query(&Filter::default(), Sort::AddedDesc, 0, 20)
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].id, article_id);
    }
    assert_no_text_in_dir(&config_b, &[key.as_str(), "qk_"]);
    // 已是当前：手动同步返回 UpToDate。
    let up_to_date = sync_now(&ctx_b, true, CloudSyncTrigger::ManualSync, NOW + 200);
    assert_eq!(
        up_to_date.outcome.as_ref().map(|o| o.kind),
        Some(CloudSyncOutcomeKind::UpToDate)
    );

    // 生成配对码不污染任何配置文件。
    let pairing = fullfold_app::bg::cloud_sync::create_pairing_code(&ctx_a)
        .expect("生成一次性配对码");
    assert!(pairing.code.starts_with("qp_"));
    assert_no_text_in_dir(&config_a, &[pairing.code.as_str()]);

    // 断开：删除密钥与连接配置，保留本地图库与云端数据。
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some(library_id.clone()));
    let library_gen = state.library_gen;
    assert!(state.apply_update(update_a, NOW));
    assert!(state.apply_pairing_code(library_gen, Ok(pairing.clone())));
    assert!(state.pairing_code.is_some());
    let off = disconnect(&ctx_a, NOW + 1_000);
    assert!(state.apply_update(off, NOW + 1_000));
    assert!(state.connection.is_none());
    assert_eq!(state.status, CloudSyncStatus::Disabled);
    assert_eq!(state.sidebar_indicator().label, "云同步未开启");
    assert!(state.key_hint.is_none());
    assert!(state.pairing_code.is_none());
    assert!(!connection_path(&config_a, &library_id).exists());
    assert_eq!(store_a.load(&account).unwrap(), None);
    assert_eq!(load_connection(&config_a, &library_id), None);
    assert!(root_a.join(".fullfold").join("library.json").is_file());
    assert!(item_dir(&root_a, &article_id).join("item.json").is_file());
    assert_eq!(
        stub.head().expect("断开不应删除云端数据").seq, head_seq_after_b
    );
    assert_no_text_in_dir(&config_a, &[key.as_str(), "qk_", pairing.code.as_str()]);

    // 非法密钥本地拒绝且不改写现有连接/凭据。
    let empty_err =
        save_connection_and_sync(&ctx_a, &config, &CloudSecret::self_hosted("   "), false, NOW)
            .unwrap_err();
    assert_eq!(empty_err, "请填写连接密钥。");
    let space_err = save_connection_and_sync(
        &ctx_a,
        &config,
        &CloudSecret::self_hosted("qk_bad key"),
        false,
        NOW,
    )
    .unwrap_err();
    assert_eq!(space_err, "连接密钥不能包含空白或控制字符。");
    let mismatch_err =
        save_connection_and_sync(&ctx_a, &config, &CloudSecret::s3("alice", "secret"), false, NOW)
            .unwrap_err();
    assert_eq!(mismatch_err, "凭据类型与连接方式不匹配，请重新填写。");
    assert_eq!(store_a.load(&account).unwrap(), None);
    assert!(!connection_path(&config_a, &library_id).exists());
}

// ---------------------------------------------------------------- 4. 状态映射与脱敏

#[test]
fn cloud_sync_selfhost_state_mapping_and_redaction() {
    // 脱敏尾号：完整密钥永不出现。
    let key = "qk_0123456789abcdef";
    let hint = secret_key_hint(&CloudSecret::self_hosted(key)).unwrap();
    assert_eq!(hint, "qk_••••cdef");
    assert!(!hint.contains(key));
    assert_eq!(
        secret_key_hint(&CloudSecret::self_hosted("qk_1234")).as_deref(),
        Some("qk_••••")
    );
    assert_eq!(
        secret_key_hint(&CloudSecret::self_hosted("example-non-prefixed-key")).as_deref(),
        Some("••••-key")
    );
    assert_eq!(
        secret_key_hint(&CloudSecret::s3("alice-key", "secret-value")),
        None
    );

    // PairingCodeView / RevealedConnectionKey Debug 脱敏。
    let view = PairingCodeView {
        code: "qp_secret_code_value".to_string(),
        expires_at_ms: 42,
    };
    assert!(!format!("{view:?}").contains("qp_secret_code_value"));
    assert!(format!("{view:?}").contains("redacted"));
    assert!(!view.is_expired(41));
    assert!(view.is_expired(42));
    let revealed = RevealedConnectionKey::new("qk_revealed_secret".to_string());
    assert!(!format!("{revealed:?}").contains("qk_revealed_secret"));
    assert_eq!(revealed.as_str(), "qk_revealed_secret");

    // 状态应用按库代次隔离，错误清空健康结果，配对码错误保留旧码并记录人话。
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib_sh".to_string()));
    let library_gen = state.library_gen;
    let health = HealthInfo {
        ok: true,
        service: "fullfold-cloud-sync".to_string(),
        protocol: SELFHOST_PROTOCOL.to_string(),
        storage: "do".to_string(),
    };
    assert!(!state.apply_selfhost_health(library_gen + 100, Ok(health.clone())));
    assert!(state.selfhost_health.is_none());
    assert!(state.apply_selfhost_health(library_gen, Ok(health.clone())));
    assert_eq!(state.selfhost_health, Some(health));
    assert!(state.selfhost_error.is_none());
    assert!(state.apply_selfhost_health(library_gen, Err("服务器响应异常：x".to_string())));
    assert!(state.selfhost_health.is_none());
    assert_eq!(state.selfhost_error.as_deref(), Some("服务器响应异常：x"));
    assert!(state.apply_pairing_code(library_gen, Err("请求过于频繁".to_string())));
    assert_eq!(state.selfhost_error.as_deref(), Some("请求过于频繁"));
    assert!(!state.apply_selfhost_error(library_gen + 100, "旧代次".to_string()));
    assert_eq!(state.selfhost_error.as_deref(), Some("请求过于频繁"));

    // SelfHosted 的 Auth/Permission/Network/Quota 状态映射与 S3 一致。
    let cases = [
        (
            RemoteError::new(RemoteErrorKind::Auth),
            CloudFailureKind::Auth,
            CloudSyncStatus::AuthExpired,
        ),
        (
            RemoteError::new(RemoteErrorKind::Permission),
            CloudFailureKind::Auth,
            CloudSyncStatus::AuthExpired,
        ),
        (
            RemoteError::new(RemoteErrorKind::Network),
            CloudFailureKind::Transient,
            CloudSyncStatus::OfflineStaged,
        ),
        (
            RemoteError::new(RemoteErrorKind::QuotaExceeded),
            CloudFailureKind::Quota,
            CloudSyncStatus::QuotaFull,
        ),
    ];
    for (error, expected_kind, expected_status) in cases {
        let self_hosted = classify_remote_error(SyncBackend::SelfHosted, &error);
        let s3 = classify_remote_error(SyncBackend::S3, &error);
        assert_eq!(self_hosted.kind, expected_kind);
        assert_eq!(self_hosted.retryable, s3.retryable);
        assert_eq!(s3.kind, expected_kind);
        let status = derive_status(&CloudStatusInput {
            connected: true,
            enabled: true,
            paused: false,
            syncing: false,
            open_conflicts: 0,
            pending_local_change: false,
            skipped_oversize: 0,
            last_failure: Some(&self_hosted),
        });
        assert_eq!(status, expected_status);
    }
    let auth = classify_remote_error(
        SyncBackend::SelfHosted,
        &RemoteError::new(RemoteErrorKind::Auth),
    );
    assert_eq!(auth.message, "连接密钥无效，请重新复制。");
    let quota = classify_remote_error(
        SyncBackend::SelfHosted,
        &RemoteError::new(RemoteErrorKind::QuotaExceeded),
    );
    assert_eq!(quota.message, "服务器存储空间不足，请清理后重试。");

    // 真实 SelfHostedRemote 工厂可在不联网的情况下构造（仅在显式操作才发请求）。
    let built = build_remote(
        &CloudConnectionConfig::new_self_hosted("自部署", "https://sync.example.com"),
        &CloudSecret::self_hosted("qk_example_key_1234"),
    )
    .expect("自部署远端工厂应构造成功");
    drop(built);
    assert!(build_remote(
        &CloudConnectionConfig::new_self_hosted("自部署", "https://sync.example.com"),
        &CloudSecret::s3("alice", "secret"),
    )
    .is_err());
}

// ---------------------------------------------------------------- 5. 库元数据 canonical 顺序回归

#[test]
fn cloud_sync_library_extra_field_merge_converges_up_to_date() {
    let tmp = tempfile::tempdir().unwrap();
    let root_a = tmp.path().join("lib_a");
    let root_b = tmp.path().join("lib_b");
    let config_a = tmp.path().join("cfg_a");
    let config_b = tmp.path().join("cfg_b");
    {
        let backend = Fullfold::open(&root_a).unwrap();
        capture_article(&backend, "库元数据合并文章", BASE_TEXT);
    }
    // 未知 extra 字段 + 空 tag_styles（正常库 skip_serializing 不写出）。
    edit_library_file(&root_a, "legacy_extra", serde_json::json!({"keep": true}));
    let raw_lib: serde_json::Value =
        serde_json::from_slice(&fs::read(root_a.join(".fullfold").join("library.json")).unwrap())
            .unwrap();
    assert!(
        raw_lib.get("tag_styles").is_none(),
        "前提：本地 library.json 未写出空 tag_styles"
    );
    assert_eq!(raw_lib["legacy_extra"], serde_json::json!({"keep": true}));

    let remote = MemoryRemote::new();
    let engine_a = SyncEngine::open(&root_a, &config_a, "设备A").unwrap();
    engine_a
        .start_sync_scope(fullfold_core::sync::SyncScope::default())
        .unwrap();
    let out_a = engine_a.sync_once(&remote, NOW).unwrap();
    assert_eq!(out_a.status, SyncOutcomeStatus::Uploaded { seq: 1 });

    // 第二台设备本地无条目，首次同步应直接复用远端树（不得因库元数据键序生成多余提交）。
    clone_library_shell(&root_a, &root_b);
    let engine_b = SyncEngine::open(&root_b, &config_b, "设备B").unwrap();
    engine_b
        .start_sync_scope(fullfold_core::sync::SyncScope::default())
        .unwrap();
    let out_b = engine_b.sync_once(&remote, NOW + 100).unwrap();
    assert_eq!(
        out_b.status,
        SyncOutcomeStatus::Downloaded { seq: 1 },
        "合并输出必须与本地快照 canonical 字节一致"
    );
    let head = remote.get_head().unwrap().expect("远端应有头部");
    assert_eq!(head.head.seq, 1, "不得产生额外合并提交");

    // 合并落盘后重新快照：库元数据字节与远端树中的 meta/library.json 完全一致。
    let after_b = Snapshot::from_library(&root_b, &SnapshotOptions::default()).unwrap();
    let commit_bytes = remote
        .get_object(&ObjectKey::Commit(head.head.commit.clone()))
        .unwrap()
        .expect("远端 commit 对象");
    let commit = Commit::parse(&commit_bytes).unwrap();
    let tree_bytes = remote
        .get_object(&ObjectKey::Tree(commit.tree.clone()))
        .unwrap()
        .expect("远端 tree 对象");
    let tree = Tree::parse(&tree_bytes).unwrap();
    let library_entry = tree
        .entries
        .iter()
        .find(|entry| entry.path == "meta/library.json")
        .expect("树应含 meta/library.json");
    let remote_library = remote
        .get_object(&ObjectKey::Blob(library_entry.sha.clone()))
        .unwrap()
        .expect("远端库元数据对象");
    assert_eq!(after_b.library.bytes, remote_library);
    assert_eq!(after_b.tree_sha, commit.tree);

    // 二次同步：两台设备都返回 UpToDate，且不追加同步日志。
    let log_len_b = engine_b.load_state().unwrap().log.len();
    let out_b2 = engine_b.sync_once(&remote, NOW + 200).unwrap();
    assert_eq!(out_b2.status, SyncOutcomeStatus::UpToDate);
    let state_b = engine_b.load_state().unwrap();
    assert_eq!(state_b.log.len(), log_len_b, "UpToDate 不得追加同步日志");
    assert_eq!(state_b.last_head.as_ref().map(|saved| saved.seq), Some(1));

    let log_len_a = engine_a.load_state().unwrap().log.len();
    let out_a2 = engine_a.sync_once(&remote, NOW + 300).unwrap();
    assert_eq!(out_a2.status, SyncOutcomeStatus::UpToDate);
    let state_a = engine_a.load_state().unwrap();
    assert_eq!(state_a.log.len(), log_len_a, "设备 A 也不得追加同步日志");
}

// ---------------------------------------------------------------- 5. 控制类任务不排队

#[test]
fn cloud_sync_selfhost_control_jobs_bypass_slow_sync_lane() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let config_dir = tmp.path().join("config");
    let backend = Fullfold::open(&root).unwrap();
    capture_article(&backend, "控制任务文章", BASE_TEXT);
    let library_id = backend.info().id;
    let store: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());
    let mut stub_config = StubConfig::default();
    stub_config.head_delay_ms = 1_500;
    let stub = Stub::start(stub_config);
    let base = stub.base_url();
    let key = stub.connection_key();
    let ctx = CloudSyncContext::new(
        root.clone(),
        config_dir.clone(),
        library_id.clone(),
        1,
        Edition::Dev,
        "测试设备",
        store.clone(),
        default_remote_factory(),
    );
    let config = CloudConnectionConfig::new_self_hosted("自部署", format!("{base}/"));
    let secret = CloudSecret::self_hosted(key.clone());
    save_connection_and_sync(&ctx, &config, &secret, false, NOW).unwrap();
    let (mut scheduler, buf) = start_scheduler(config_dir.clone(), store.clone());
    let lib_target = target(&root, &library_id, 1);

    // 长同步（/v1/head 延迟 1.5s）占住串行 lane：生成配对码与显示密钥必须立刻回包。
    scheduler.submit(CloudSyncJob::CloudSyncSyncNow {
        target: lib_target.clone(),
    });
    let started = Instant::now();
    scheduler.submit(CloudSyncJob::CloudSyncCreatePairingCode {
        target: lib_target.clone(),
    });
    let pairing = wait_pairing_code(&buf).expect("生成配对码不应排队等同步");
    assert!(pairing.code.starts_with("qp_"));
    assert!(
        started.elapsed() < Duration::from_millis(1_200),
        "配对码被长同步阻塞：{:?}",
        started.elapsed()
    );
    let started = Instant::now();
    scheduler.submit(CloudSyncJob::CloudSyncRevealConnectionKey {
        target: lib_target.clone(),
    });
    assert_eq!(wait_reveal(&buf).expect("显示密钥不应排队等同步"), key);
    assert!(
        started.elapsed() < Duration::from_millis(1_200),
        "显示密钥被长同步阻塞：{:?}",
        started.elapsed()
    );
    scheduler.shutdown(Duration::from_millis(500));
}
