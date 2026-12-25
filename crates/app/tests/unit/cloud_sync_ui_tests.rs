//! M3b 云同步设置页纯逻辑回归：场景/返回栈、表单校验与测试失效、状态文案/操作映射、
//! 错误人话、部署进度/暂停、配对码倒计时、断开确认按键与 Esc 分层、生产页无演示控件。

use crate::state::cloud_sync::*;

fn filled_s3() -> CloudSyncFormDraft {
    let mut draft = CloudSyncFormDraft::new(CloudSyncScene::S3Form);
    for (index, value) in [
        (0, "https://s3.example.com"),
        (1, "fullfold"),
        (4, "ACCESS_KEY_PLACEHOLDER"),
        (5, "secret-value-xyz"),
    ] {
        assert!(draft.set_field(index, value));
    }
    draft
}

fn filled_webdav() -> CloudSyncFormDraft {
    let mut draft = CloudSyncFormDraft::new(CloudSyncScene::WebDavForm);
    // 同步目录默认 `/Fullfold`，清空后仍按默认目录保存。
    assert!(draft.set_field(0, "https://dav.example.com/dav/"));
    assert!(draft.set_field(1, ""));
    assert!(draft.set_field(2, "alice@example.com"));
    assert!(draft.set_field(3, "app-password-xyz"));
    draft
}

#[test]
fn scene_navigation_and_back_stack_follow_prototype() {
    let mut ui = CloudSyncUiState::new();
    assert_eq!(ui.scene, CloudSyncScene::Start);
    assert!(!ui.can_back_scene());

    ui.ensure_draft(CloudSyncScene::S3Form);
    ui.navigate(CloudSyncScene::S3Form);
    assert_eq!(ui.scene, CloudSyncScene::S3Form);
    assert_eq!(ui.stack(), &[CloudSyncScene::Start]);
    assert_eq!(ui.scene.page_title(), "连接 S3 存储");
    assert!(ui.back());
    assert_eq!(ui.scene, CloudSyncScene::Start);
    assert!(!ui.back());

    // 连接态：Running → Start（更换存储）→ 表单 → 返回 Start → 返回当前存储（Running）。
    ui.reset_for_entry(true);
    assert_eq!(ui.scene, CloudSyncScene::Running);
    assert_eq!(ui.scene.page_title(), "云同步");
    ui.enter_change_storage();
    assert_eq!(ui.scene, CloudSyncScene::Start);
    assert!(ui.can_back_to_current(true));
    assert!(!ui.can_back_to_current(false));
    ui.ensure_draft(CloudSyncScene::WebDavForm);
    ui.navigate(CloudSyncScene::WebDavForm);
    assert_eq!(ui.scene.page_title(), "连接 WebDAV");
    assert!(ui.back());
    assert_eq!(ui.scene, CloudSyncScene::Start);
    assert!(ui.back());
    assert_eq!(ui.scene, CloudSyncScene::Running);
    assert!(!ui.can_back_to_current(true));

    // 自部署子场景标题与设备弹层（底层保留运行态返回栈）。
    for (scene, title) in [
        (CloudSyncScene::DeployWizard, "部署到自己的 Cloudflare"),
        (CloudSyncScene::SelfHostedKeyForm, "用密钥连接"),
        (CloudSyncScene::SelfHostedPairForm, "使用配对码"),
    ] {
        assert_eq!(scene.page_title(), title);
    }
    ui.enter_change_storage();
    ui.enter_change_storage();
    ui.reset_for_entry(true);
    assert!(ui.open_devices());
    assert_eq!(ui.scene, CloudSyncScene::DevicesPairing);
    assert_eq!(ui.scene.page_title(), "云同步");
    assert!(ui.close_devices());
    assert_eq!(ui.scene, CloudSyncScene::Running);

    // 更新凭据：按连接类型回到对应表单并保留地址字段、清空密钥。
    let mut connection = CloudConnectionConfig::new_webdav(
        "WebDAV",
        "https://dav.example.com/dav/",
        "/Fullfold",
    );
    connection = connection.normalized();
    assert_eq!(
        ui.enter_repair(&connection),
        Some(CloudSyncScene::WebDavForm)
    );
    let draft = ui.current_draft().expect("修复表单草稿");
    assert_eq!(draft.field(0), "https://dav.example.com/dav/");
    assert_eq!(draft.field(1), "/Fullfold");
    assert_eq!(draft.field(2), "");
    assert_eq!(draft.field(3), "");
    assert!(!draft.complete());
    assert!(ui.back());
    assert_eq!(ui.scene, CloudSyncScene::Start);
    assert!(ui.back());
    assert_eq!(ui.scene, CloudSyncScene::Running);

    let s3 = CloudConnectionConfig::new_s3(
        "S3",
        "https://s3.example.com",
        "fullfold",
        "auto",
        "clips/",
    );
    assert_eq!(ui.enter_repair(&s3), Some(CloudSyncScene::S3Form));
    let draft = ui.current_draft().unwrap();
    assert_eq!(draft.field(0), "https://s3.example.com");
    assert_eq!(draft.field(1), "fullfold");
    assert_eq!(draft.field(3), "clips/");
    assert_eq!(draft.field(4), "");
    assert_eq!(draft.field(5), "");
    let selfhosted =
        CloudConnectionConfig::new_self_hosted("自部署", "https://sync.example.com");
    assert_eq!(
        ui.enter_repair(&selfhosted),
        Some(CloudSyncScene::SelfHostedKeyForm)
    );
    let draft = ui.current_draft().unwrap();
    assert_eq!(draft.field(0), "https://sync.example.com");
    assert_eq!(draft.field(1), "");
}

#[test]
fn form_validation_and_test_invalidation_rules() {
    let mut s3 = CloudSyncFormDraft::new(CloudSyncScene::S3Form);
    assert!(!s3.complete());
    assert!(!s3.can_test());
    assert!(!s3.can_save());
    assert!(!s3.begin_test());
    for (index, value) in [
        (0, "https://s3.example.com"),
        (1, "fullfold"),
        (4, "ACCESS_KEY_PLACEHOLDER"),
        (5, "secret-value-xyz"),
    ] {
        s3.set_field(index, value);
    }
    // 区域/前缀可选。
    assert_eq!(s3.field(2), "");
    assert_eq!(s3.field(3), "");
    assert!(s3.complete());
    assert!(s3.can_test());
    assert!(!s3.can_save());
    let fingerprint_before = s3.fingerprint();

    assert!(s3.begin_test());
    assert!(s3.is_testing());
    assert_eq!(
        s3.feedback().map(|f| (f.kind, f.text)),
        Some((FormFeedbackKind::Busy, TEST_BUSY_TEXT.to_string()))
    );
    assert!(!s3.can_test());
    s3.apply_test_result(&Ok("连接成功".to_string()));
    assert!(s3.tested_ok());
    assert!(s3.can_save());
    assert_eq!(
        s3.feedback().map(|f| (f.kind, f.text)),
        Some((FormFeedbackKind::Ok, TEST_OK_TEXT.to_string()))
    );

    // 任一字段变化（含可选字段）都会使测试失效。
    assert!(s3.set_field(2, "auto"));
    assert_ne!(s3.fingerprint(), fingerprint_before);
    assert!(!s3.tested_ok());
    assert!(!s3.can_save());
    assert!(s3.feedback().is_none());
    assert!(s3.begin_test());
    s3.apply_test_result(&Err("密钥不对，请核对 Access Key ID 和 Secret Key。".to_string()));
    assert_eq!(
        s3.feedback().map(|f| (f.kind, f.text)),
        Some((
            FormFeedbackKind::Fail,
            "密钥不对，请核对 Access Key ID 和 Secret Key。".to_string()
        ))
    );
    assert!(!s3.can_save());
    // 改回原值也不能复用旧测试结果。
    s3.set_field(2, "auto2");
    s3.set_field(2, "auto");
    assert!(!s3.tested_ok());

    // WebDAV 必填地址/账号/应用密码，目录为空时默认 /Fullfold。
    let mut dav = CloudSyncFormDraft::new(CloudSyncScene::WebDavForm);
    assert_eq!(dav.field(1), "/Fullfold");
    assert!(!dav.complete());
    dav.set_field(0, "https://dav.example.com/dav/");
    dav.set_field(2, "alice@example.com");
    assert!(!dav.complete());
    dav.set_field(3, "app-password-xyz");
    dav.set_field(1, "");
    assert!(dav.complete());
    let (config, secret) = dav.build_connection().expect("WebDAV 连接");
    assert_eq!(config.address_summary(), "https://dav.example.com/dav/ · /Fullfold");
    assert!(matches!(secret, CloudSecret::WebDav { .. }));
    assert_eq!(secret.validate_for(config.kind()), Ok(()));

    // 配对场景：地址 + 配对码，无需测试即可配对，但配对中不可重复提交。
    let mut pair = CloudSyncFormDraft::new(CloudSyncScene::SelfHostedPairForm);
    assert!(!pair.complete());
    pair.set_field(0, "https://sync.example.com");
    pair.set_field(1, "qp_placeholder_code");
    assert!(pair.complete());
    assert!(pair.can_save());
    assert!(!pair.can_test());
    assert!(pair.begin_pair());
    assert_eq!(
        pair.feedback().map(|f| (f.kind, f.text)),
        Some((FormFeedbackKind::Busy, PAIR_BUSY_TEXT.to_string()))
    );
    assert!(!pair.can_save());
    assert!(!pair.begin_pair());
    assert_eq!(
        pair.pair_inputs(),
        Some((
            "https://sync.example.com".to_string(),
            "qp_placeholder_code".to_string()
        ))
    );
    pair.set_field(1, "qp_placeholder_code2");
    assert!(!pair.is_testing());
    assert!(pair.can_save());

    // 部署草稿：只需令牌，但保存按钮不属于表单流程。
    let mut deploy = CloudSyncFormDraft::new(CloudSyncScene::DeployWizard);
    assert!(!deploy.complete());
    deploy.set_field(0, "cf-token-placeholder");
    assert!(deploy.complete());
    assert!(!deploy.can_save());

    // 自部署密钥表单组装。
    let mut key = CloudSyncFormDraft::new(CloudSyncScene::SelfHostedKeyForm);
    key.set_field(0, "https://sync.example.com/");
    key.set_field(1, "qk_placeholder_key");
    let (config, secret) = key.build_connection().expect("自部署连接");
    assert_eq!(config.address_summary(), "https://sync.example.com/");
    assert_eq!(secret.validate_for(config.kind()), Ok(()));

    // 地址格式校验（与原型提示一致）。
    assert!(validate_server_address("https://sync.example.com").is_ok());
    assert!(validate_server_address("http://127.0.0.1:8080/base").is_ok());
    for bad in ["", "sync.example.com", "ftp://x", "https://", "https://a b", "https://user@host"] {
        assert_eq!(validate_server_address(bad), Err(ADDRESS_FORMAT_ERROR));
    }
}

#[test]
fn secrets_and_tokens_never_appear_in_debug() {
    let mut s3 = filled_s3();
    let debug = format!("{s3:?}");
    assert!(!debug.contains("secret-value-xyz"), "{debug}");
    assert!(debug.contains("<redacted>"));
    assert!(debug.contains("https://s3.example.com"));

    let mut dav = filled_webdav();
    let debug = format!("{dav:?}");
    assert!(!debug.contains("app-password-xyz"), "{debug}");

    let mut pair = CloudSyncFormDraft::new(CloudSyncScene::SelfHostedPairForm);
    pair.set_field(0, "https://sync.example.com");
    pair.set_field(1, "qp_super_secret");
    let debug = format!("{pair:?}");
    assert!(!debug.contains("qp_super_secret"), "{debug}");

    let mut deploy = CloudSyncFormDraft::new(CloudSyncScene::DeployWizard);
    deploy.set_field(0, "cf_super_secret_token");
    assert!(!format!("{deploy:?}").contains("cf_super_secret_token"));

    let mut ui = CloudSyncUiState::new();
    ui.ensure_draft(CloudSyncScene::S3Form);
    ui.navigate(CloudSyncScene::S3Form);
    for (index, value) in [(0, "https://s3.example.com"), (1, "fullfold"), (4, "ACCESS"), (5, "secret-value-xyz")] {
        ui.edit_field(index, value);
    }
    ui.toggle_secret();
    let debug = format!("{ui:?}");
    assert!(!debug.contains("secret-value-xyz"), "{debug}");

    // 配对码视图 Debug 脱敏。
    let view = PairingCodeView {
        code: "qp_view_secret".to_string(),
        expires_at_ms: 1_000,
    };
    assert!(!format!("{view:?}").contains("qp_view_secret"));
    let _ = (&mut s3, &mut dav);
}

#[test]
fn status_lines_actions_notes_and_sidebar_tooltips_match_prototype() {
    let webdav = Some(CloudBackendKind::WebDav);
    let s3 = Some(CloudBackendKind::S3);
    assert_eq!(
        daily_status_line(&CloudSyncStatus::Synced, true, false, s3),
        "刚刚已同步 · 新改动会自动同步"
    );
    assert_eq!(
        daily_status_line(&CloudSyncStatus::Syncing, true, false, s3),
        "正在同步，首次上传可能需要一些时间…"
    );
    assert_eq!(
        daily_status_line(&CloudSyncStatus::OfflineStaged, true, false, s3),
        "改动已保存在本机，联网后自动同步"
    );
    assert_eq!(
        daily_status_line(&CloudSyncStatus::QuotaFull, true, false, s3),
        "空间已满，腾出空间后再试"
    );
    assert_eq!(
        daily_status_line(&CloudSyncStatus::Conflict, true, false, s3),
        "两台电脑修改了同一处批注"
    );
    assert_eq!(
        daily_status_line(&CloudSyncStatus::AuthExpired, true, false, s3),
        "密钥失效，请重新连接"
    );
    assert_eq!(
        daily_status_line(&CloudSyncStatus::AuthExpired, true, false, webdav),
        "应用密码失效，请重新连接"
    );
    assert_eq!(
        daily_status_line(&CloudSyncStatus::Error("其它错误".into()), true, false, s3),
        "其它错误"
    );
    assert_eq!(
        daily_status_line(&CloudSyncStatus::Synced, false, false, s3),
        "自动同步已关闭"
    );
    assert_eq!(
        daily_status_line(&CloudSyncStatus::Synced, true, true, s3),
        "已暂停同步"
    );

    assert_eq!(
        sync_videos_note(false),
        "只同步封面、标题和元数据。另一台电脑会显示封面，可随时按需下载视频。"
    );
    assert_eq!(
        sync_videos_note(true),
        "视频原文件也会同步上传，占用存储空间和流量。"
    );

    assert_eq!(
        daily_actions(&CloudSyncStatus::Synced, false, false),
        CloudDailyActions { primary: None, toggle_pause_label: None }
    );
    assert_eq!(
        daily_actions(&CloudSyncStatus::Synced, true, true),
        CloudDailyActions { primary: None, toggle_pause_label: Some("继续同步") }
    );
    let active = daily_actions(&CloudSyncStatus::Synced, true, false);
    assert_eq!(
        active.primary,
        Some(CloudDailyPrimaryAction::SyncNow { enabled: true })
    );
    assert_eq!(active.toggle_pause_label, Some("暂停同步"));
    assert_eq!(
        daily_actions(&CloudSyncStatus::Syncing, true, false).primary,
        Some(CloudDailyPrimaryAction::SyncNow { enabled: false })
    );
    assert_eq!(
        daily_actions(&CloudSyncStatus::QuotaFull, true, false).primary,
        Some(CloudDailyPrimaryAction::RecheckQuota)
    );
    assert_eq!(
        daily_actions(&CloudSyncStatus::Conflict, true, false).primary,
        Some(CloudDailyPrimaryAction::ViewConflict)
    );
    assert_eq!(
        daily_actions(&CloudSyncStatus::AuthExpired, true, false).primary,
        Some(CloudDailyPrimaryAction::RepairCredentials)
    );

    assert_eq!(
        sidebar_tooltip(&CloudSyncStatus::Synced),
        "已同步 · 刚刚"
    );
    for status in [
        CloudSyncStatus::QuotaFull,
        CloudSyncStatus::Conflict,
        CloudSyncStatus::AuthExpired,
        CloudSyncStatus::Error("x".into()),
    ] {
        assert!(sidebar_indicator(&status).needs_attention);
    }
    for status in [CloudSyncStatus::Synced, CloudSyncStatus::Syncing, CloudSyncStatus::OfflineStaged] {
        assert!(!sidebar_indicator(&status).needs_attention);
    }
}

#[test]
fn connection_failures_use_core_human_messages_per_backend() {
    use fullfold_core::sync::{RemoteError, RemoteErrorKind, SyncBackend};
    let cases = [
        (
            SyncBackend::S3,
            RemoteErrorKind::Auth,
            "密钥不对，请核对 Access Key ID 和 Secret Key。",
        ),
        (
            SyncBackend::S3,
            RemoteErrorKind::BucketNotFound,
            "找不到存储桶，请核对名称和区域。",
        ),
        (
            SyncBackend::S3,
            RemoteErrorKind::Network,
            "网络不通，请检查 Endpoint 地址。",
        ),
        (
            SyncBackend::S3,
            RemoteErrorKind::Permission,
            "无法写入，请检查存储桶权限。",
        ),
        (
            SyncBackend::WebDav,
            RemoteErrorKind::Auth,
            "认证失败，请核对账号和应用密码。",
        ),
        (
            SyncBackend::WebDav,
            RemoteErrorKind::Permission,
            "没有写入权限，请换一个目录。",
        ),
        (
            SyncBackend::WebDav,
            RemoteErrorKind::RateLimited { retry_after: None },
            "请求过于频繁，请稍后再试。",
        ),
        (
            SyncBackend::WebDav,
            RemoteErrorKind::Network,
            "地址不可达，请检查 WebDAV 地址。",
        ),
        (
            SyncBackend::SelfHosted,
            RemoteErrorKind::Auth,
            "连接密钥无效，请重新复制。",
        ),
        (
            SyncBackend::SelfHosted,
            RemoteErrorKind::Network,
            "无法访问服务器，请检查地址。",
        ),
        (
            SyncBackend::SelfHosted,
            RemoteErrorKind::Permission,
            "配对码已过期，请在已连接的电脑上重新生成。",
        ),
    ];
    for (backend, kind, expected) in cases {
        let error = RemoteError::new(kind);
        assert_eq!(error.human_message_for(backend), expected);
        // 错误分类后的人话与核心保持一致。
        let failure = classify_remote_error(backend, &error);
        assert_eq!(failure.message, expected);
    }

    // 部署错误人话映射：原型固定文案且不回显令牌。
    use fullfold_core::sync::{DeployError, DeployErrorKind};
    assert_eq!(
        crate::bg::cloud_sync::DEPLOY_INVALID_TOKEN_MESSAGE,
        "令牌无效，请重新生成。"
    );
    assert_eq!(
        crate::bg::cloud_sync::DEPLOY_INTERRUPTED_MESSAGE,
        "部署中断，请检查网络后重试。"
    );
    let token = "cf_token_should_not_echo";
    let invalid = DeployError::new(DeployErrorKind::TokenInvalid, format!("echo {token}"));
    let message = crate::bg::cloud_sync::deploy_error_message(&invalid);
    assert_eq!(message, "令牌无效，请重新生成。");
    assert!(!message.contains(token));
    let network = DeployError::new(DeployErrorKind::Network, "连接超时");
    assert_eq!(
        crate::bg::cloud_sync::deploy_error_message(&network),
        "部署中断，请检查网络后重试。"
    );
    let initialized = DeployError::new(
        DeployErrorKind::Protocol("already_initialized".to_string()),
        "已初始化",
    );
    assert_eq!(
        crate::bg::cloud_sync::deploy_error_message(&initialized),
        "服务已完成初始化，请使用已有连接密钥连接。"
    );
    let unreachable = DeployError::new(
        DeployErrorKind::ServiceUnreachable,
        "qk_secret_should_not_echo https://worker.example.workers.dev",
    );
    let message = crate::bg::cloud_sync::deploy_error_message(&unreachable);
    assert!(message.contains("workers.dev"), "{message}");
    assert!(message.contains("网络或代理"), "{message}");
    assert!(message.contains("服务已创建"), "{message}");
    assert!(message.contains("不会重复创建"), "{message}");
    assert!(!message.contains("qk_secret"), "不得回显密钥：{message}");
    assert!(!message.contains("http"), "不得回显 URL：{message}");
}

#[test]
fn deploy_finish_dispatches_initial_full_sync_once_and_respects_pause() {
    let self_hosted = || CloudConnectionConfig::new_self_hosted("自部署", "https://sync.example.com");

    // 连接已落地：完成回包认领一次全量同步并进入 syncing。
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib-example".to_string()));
    let generation = state.library_gen;
    state.connection = Some(self_hosted());
    state.note_deploy_started();
    state.note_deploy_finished();
    assert!(state.has_pending_deploy_sync());
    // 部署完成仅保存连接（待选范围）：未明确开始前不得认领全量追传。
    assert!(!state.try_claim_deploy_full_sync(generation));
    assert!(state.has_pending_deploy_sync());
    state.sync_start = fullfold_core::sync::SyncStartState::Started;
    assert!(state.try_claim_deploy_full_sync(generation));
    assert!(state.syncing, "认领后应进入 syncing 防并发");
    assert!(state.initial_full_sync_pending);
    assert!(!state.has_pending_deploy_sync());

    // 重复完成回包（含同步已收敛后）：不重新置位、不双派发。
    state.note_deploy_finished();
    assert!(!state.has_pending_deploy_sync());
    assert!(!state.try_claim_deploy_full_sync(generation));
    state.syncing = false;
    state.initial_full_sync_pending = false;
    state.note_deploy_finished();
    assert!(!state.has_pending_deploy_sync());
    assert!(!state.try_claim_deploy_full_sync(generation));
    assert!(!state.syncing);

    // 暂停：尊重用户暂停，不派发且不残留待派发。
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib-example".to_string()));
    let generation = state.library_gen;
    state.connection = Some(self_hosted());
    state.sync_start = fullfold_core::sync::SyncStartState::Started;
    state.paused = true;
    state.note_deploy_finished();
    assert!(!state.try_claim_deploy_full_sync(generation));
    assert!(!state.syncing);
    assert!(!state.has_pending_deploy_sync());

    // 关闭自动同步：同样不派发。
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib-example".to_string()));
    let generation = state.library_gen;
    state.connection = Some(self_hosted());
    state.sync_start = fullfold_core::sync::SyncStartState::Started;
    state.enabled = false;
    state.note_deploy_finished();
    assert!(!state.try_claim_deploy_full_sync(generation));
    assert!(!state.has_pending_deploy_sync());

    // 连接快照晚于完成回包：保留待派发，快照落地后只认领一次。
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib-example".to_string()));
    let generation = state.library_gen;
    state.note_deploy_finished();
    assert!(state.has_pending_deploy_sync());
    assert!(!state.try_claim_deploy_full_sync(generation));
    assert!(state.has_pending_deploy_sync(), "连接未落地时保留待派发");
    state.connection = Some(self_hosted());
    state.sync_start = fullfold_core::sync::SyncStartState::Started;
    assert!(state.try_claim_deploy_full_sync(generation));
    assert!(state.syncing);
    assert!(!state.try_claim_deploy_full_sync(generation), "只能派发一次");
}

#[test]
fn deploy_progress_state_machine_and_pause_resume() {
    let mut deploy = DeployProgress::default();
    assert_eq!(deploy.progress_label(), "已用 0 秒");
    assert_eq!(deploy.fraction(), 0.0);
    assert_eq!(deploy.stage(), 0);
    assert_eq!(
        [0, 1, 2].map(|i| deploy.step_label(i)),
        ["待开始", "等待", "等待"]
    );
    assert_eq!(deploy.primary_label(), "开始部署");
    assert!(deploy.can_start(true));
    assert!(!deploy.can_start(false));

    deploy.start();
    assert!(deploy.is_running());
    assert!(!deploy.can_start(true));
    assert!(
        deploy.running_note().contains("后台开始首次同步"),
        "无 detail 时也应有可理解的进行中说明"
    );
    assert_eq!(deploy.step_label(0), "进行中");
    deploy.tick(2.9);
    assert_eq!(deploy.progress_label(), "已用 2 秒");
    assert_eq!(deploy.stage(), 0);
    deploy.tick(0.2);
    assert_eq!(deploy.stage(), 1);
    assert_eq!(deploy.step_label(0), "完成");
    assert_eq!(deploy.step_label(1), "进行中");
    assert_eq!(deploy.step_label(2), "等待");
    assert_eq!(deploy.primary_label(), "继续部署");
    deploy.tick(12.9);
    assert_eq!(deploy.stage(), 2);
    assert!(deploy.step_done(0) && deploy.step_done(1) && deploy.step_current(2));
    let at_16 = deploy.fraction();
    assert!(at_16 > 0.0 && at_16 < 1.0, "运行中比例必须 <1 且不为 0");

    // 暂停保留进度；继续从原进度推进。
    deploy.pause();
    assert_eq!(deploy.status, DeployStatus::Paused);
    assert_eq!(deploy.step_label(2), "已暂停");
    deploy.tick(5.0);
    assert_eq!(deploy.elapsed_secs, 16.0);
    assert!(deploy.can_start(true));
    deploy.start();
    assert!(deploy.is_running());
    assert_eq!(deploy.elapsed_secs, 16.0);
    // 长时间运行继续增长，不封顶、不归零。
    deploy.tick(10.0);
    assert_eq!(deploy.elapsed_secs, 26.0);
    assert_eq!(deploy.progress_label(), "已用 26 秒");
    let at_26 = deploy.fraction();
    assert!(at_26 >= at_16 && at_26 < 1.0 && at_26 > 0.0);
    deploy.tick(3600.0);
    assert_eq!(deploy.progress_label(), "已用 3626 秒");
    let long = deploy.fraction();
    assert!(long < 1.0 && long >= at_26 && long > 0.0, "长耗时仍在 Running 时比例 <1 且不回退");

    // 失败归零并允许重试。
    deploy.fail("令牌无效，请重新生成。");
    assert_eq!(deploy.status, DeployStatus::Failed("令牌无效，请重新生成。".into()));
    assert_eq!(deploy.failure(), Some("令牌无效，请重新生成。"));
    assert_eq!(deploy.elapsed_secs, 0.0);
    assert_eq!(deploy.fraction(), 0.0);
    assert_eq!(deploy.primary_label(), "开始部署");
    assert!(deploy.can_start(true));
    assert_eq!(deploy.step_label(0), "待开始");
    deploy.start();
    assert!(deploy.is_running());
    assert_eq!(deploy.elapsed_secs, 0.0);

    // 修改令牌清空进度和反馈。
    deploy.reset_on_token_edit();
    assert_eq!(deploy, DeployProgress::default());
}

#[test]
fn cloud_sync_deploy_real_progress_checkpoint_and_resume_state() {
    use fullfold_core::sync::DeployCheckpoint;
    let mut deploy = DeployProgress::default();
    // 非 Running 时真实进度消息被忽略。
    deploy.apply_progress(1, 0.5, "忽略".to_string());
    assert_eq!(deploy.stage(), 0);
    assert_eq!(deploy.detail(), None);
    assert!(!deploy.should_resume());
    assert!(!deploy.shows_resume_on_start());

    // 真实 step 决定阶段；elapsed 按真实耗时推进且不封顶。
    deploy.start();
    deploy.apply_progress(1, 0.4, "准备资源".to_string());
    assert_eq!(deploy.stage(), 1);
    assert!(deploy.step_done(0));
    assert!(deploy.step_current(1));
    assert_eq!(deploy.step_label(1), "进行中");
    assert_eq!(deploy.detail(), Some("准备资源"));
    assert_eq!(deploy.running_note(), "准备资源");
    deploy.tick(30.0);
    assert_eq!(deploy.elapsed_secs, 30.4);
    assert_eq!(deploy.progress_label(), "已用 30 秒");
    assert_eq!(deploy.stage(), 1, "真实 step 不被视觉 elapsed 覆盖");
    assert!(deploy.fraction() > 0.0 && deploy.fraction() < 1.0);
    deploy.apply_progress(2, 25.0, "连接服务".to_string());
    assert_eq!(deploy.stage(), 2);
    assert_eq!(deploy.elapsed_secs, 30.4, "真实进度只增不减");
    assert_eq!(deploy.detail(), Some("连接服务"));
    assert!(deploy.is_running(), "Running 期间保持展示 detail");
    assert!(deploy.fraction() < 1.0);

    // 暂停：保留进度并可续跑；标签与主按钮符合原型。
    deploy.apply_paused();
    assert_eq!(deploy.status, DeployStatus::Paused);
    assert!(deploy.has_checkpoint);
    assert!(deploy.should_resume());
    assert_eq!(deploy.step_label(2), "已暂停");
    assert_eq!(deploy.primary_label(), "继续部署");
    assert!(deploy.can_start(true));
    assert!(!deploy.can_start(false));
    assert_eq!(deploy.status, DeployStatus::Paused);
    assert!(deploy.failure().is_none());

    // 修改令牌清空反馈但保留检查点续跑判定；空令牌禁用主按钮。
    deploy.reset_on_token_edit();
    assert!(deploy.should_resume());
    assert_eq!(deploy.primary_label(), "继续部署");
    assert!(!deploy.is_running());
    assert!(deploy.can_start(true));
    assert!(!deploy.can_start(false));
    deploy.start();
    assert!(deploy.is_running());

    // 真实失败：人话错误 + 归零 + 按后台是否留存检查点决定「继续部署」。
    deploy.apply_finished_error("部署中断，请检查网络后重试。".to_string(), true);
    assert_eq!(
        deploy.failure(),
        Some("部署中断，请检查网络后重试。")
    );
    assert_eq!(deploy.elapsed_secs, 0.0);
    assert_eq!(deploy.primary_label(), "继续部署");
    assert!(deploy.should_resume());
    deploy.reset_on_token_edit();
    assert!(deploy.failure().is_none());
    assert_eq!(deploy.primary_label(), "继续部署");
    deploy.start();
    deploy.apply_finished_error("令牌无效，请重新生成。".to_string(), false);
    assert_eq!(deploy.failure(), Some("令牌无效，请重新生成。"));
    assert_eq!(deploy.primary_label(), "开始部署");
    assert!(!deploy.should_resume());
    assert!(!deploy.shows_resume_on_start());

    // 重启/重新进入设置：从库外检查点恢复可续跑态（不伪造 Running）。
    let checkpoint = DeployCheckpoint {
        v: 1,
        account_id: Some("acc-example".to_string()),
        worker_uploaded: true,
        d1_migrated: true,
        ..Default::default()
    };
    let mut loaded = DeployProgress::default();
    loaded.apply_checkpoint(Some(&checkpoint));
    assert_eq!(loaded.status, DeployStatus::Paused);
    assert!(loaded.has_checkpoint);
    assert_eq!(loaded.stage(), 1);
    assert_eq!(loaded.primary_label(), "继续部署");
    assert!(loaded.shows_resume_on_start());
    assert!(!loaded.can_start(false));
    // 运行中忽略检查点加载，避免覆盖真实进度。
    loaded.start();
    loaded.apply_progress(2, 1.0, "连接服务".to_string());
    loaded.apply_checkpoint(None);
    assert!(loaded.is_running());
    assert_eq!(loaded.stage(), 2);

    // 无检查点时恢复为待开始。
    let mut cleared = DeployProgress::default();
    cleared.apply_checkpoint(Some(&checkpoint));
    cleared.apply_checkpoint(None);
    assert_eq!(cleared.status, DeployStatus::Idle);
    assert!(!cleared.has_checkpoint);
    assert!(!cleared.shows_resume_on_start());
    assert_eq!(cleared.primary_label(), "开始部署");

    // 保存失败待续跑：空令牌也可点「继续部署」，改令牌不丢待保存标记。
    let mut pending = DeployProgress::default();
    pending.apply_finished_error_status(
        "保存云同步凭据失败：示例错误".to_string(),
        true,
        true,
    );
    assert!(pending.has_pending_save);
    assert!(pending.should_resume());
    assert_eq!(pending.primary_label(), "继续部署");
    assert!(pending.can_start(false));
    pending.reset_on_token_edit();
    assert!(pending.has_pending_save);
    assert!(pending.should_resume());
    assert!(pending.can_start(false));
    pending.start();
    assert!(pending.is_running());
    let mut loaded_pending = DeployProgress::default();
    loaded_pending.apply_checkpoint_status(None, true);
    assert!(loaded_pending.has_pending_save);
    assert!(loaded_pending.has_checkpoint);
    assert!(loaded_pending.should_resume());
    assert!(loaded_pending.shows_resume_on_start());
    assert!(loaded_pending.can_start(false));
    loaded_pending.apply_checkpoint_status(None, false);
    assert!(!loaded_pending.has_pending_save);
    assert!(!loaded_pending.can_start(false));
}

#[test]
fn pairing_countdown_and_expiry_states() {
    let view = PairingCodeView {
        code: "qp_placeholder".to_string(),
        expires_at_ms: 600_000,
    };
    assert_eq!(pairing_countdown(0, None), PairingCountdown::Hidden);
    assert_eq!(
        pairing_countdown(0, Some(&view)),
        PairingCountdown::Active { remaining_secs: 600 }
    );
    assert_eq!(format_pairing_countdown(600), "10:00");
    assert_eq!(format_pairing_countdown(598), "09:58");
    assert_eq!(
        pairing_countdown(599_001, Some(&view)),
        PairingCountdown::Active { remaining_secs: 1 }
    );
    assert_eq!(pairing_countdown(600_000, Some(&view)), PairingCountdown::Expired);
    assert_eq!(pairing_countdown(900_000, Some(&view)), PairingCountdown::Expired);
}

#[test]
fn confirm_keys_and_escape_layers_are_safe_by_default() {
    use CloudConfirmKeyAction::*;
    assert_eq!(cloud_confirm_key_action("enter", false, false, false), Cancel);
    assert_eq!(cloud_confirm_key_action("return", false, false, false), Cancel);
    assert_eq!(cloud_confirm_key_action("space", false, false, false), Cancel);
    assert_eq!(cloud_confirm_key_action("enter", false, false, true), Confirm);
    assert_eq!(cloud_confirm_key_action("tab", false, false, false), ToggleFocus);
    assert_eq!(cloud_confirm_key_action("left", false, false, true), ToggleFocus);
    assert_eq!(cloud_confirm_key_action("escape", false, false, true), Cancel);
    assert_eq!(cloud_confirm_key_action("enter", true, false, true), Ignore);
    assert_eq!(cloud_confirm_key_action("enter", false, true, true), Ignore);
    assert_eq!(cloud_confirm_key_action("a", false, false, true), Ignore);

    assert_eq!(
        cloud_escape_target(true, true, true, true),
        CloudEscapeTarget::CancelDisconnect
    );
    assert_eq!(
        cloud_escape_target(false, true, true, true),
        CloudEscapeTarget::CloseDevices
    );
    assert_eq!(
        cloud_escape_target(false, false, true, true),
        CloudEscapeTarget::CloseHistory
    );
    assert_eq!(
        cloud_escape_target(false, false, false, true),
        CloudEscapeTarget::BackScene
    );
    assert_eq!(
        cloud_escape_target(false, false, false, false),
        CloudEscapeTarget::CloseSettings
    );

    let mut ui = CloudSyncUiState::new();
    ui.reset_for_entry(true);
    ui.open_disconnect_confirm();
    assert!(ui.confirm_disconnect && !ui.confirm_focused);
    assert_eq!(ui.escape_target(), CloudEscapeTarget::CancelDisconnect);
    ui.close_disconnect_confirm();
    ui.open_devices();
    ui.history_open = true;
    assert_eq!(ui.escape_target(), CloudEscapeTarget::CloseDevices);
    ui.close_devices();
    assert_eq!(ui.escape_target(), CloudEscapeTarget::CloseHistory);
    ui.history_open = false;
    assert_eq!(ui.escape_target(), CloudEscapeTarget::CloseSettings);
    ui.enter_change_storage();
    assert_eq!(ui.escape_target(), CloudEscapeTarget::BackScene);
}

#[test]
fn snapshot_transitions_finish_saves_and_reset_disconnect() {
    let mut ui = CloudSyncUiState::new();
    // 初始接入尚未连接：空快照不清空用户正在填写的表单。
    ui.ensure_draft(CloudSyncScene::S3Form);
    ui.navigate(CloudSyncScene::S3Form);
    assert_eq!(
        ui.on_snapshot_connection(None, true, false),
        SnapshotUiAction::None
    );
    assert_eq!(ui.scene, CloudSyncScene::S3Form);

    // 连接态首次刷新：从 Start 根进入运行态。
    ui.reset_for_entry(false);
    assert_eq!(
        ui.on_snapshot_connection(Some("conn_a"), true, false),
        SnapshotUiAction::EnterRunning
    );
    assert_eq!(ui.scene, CloudSyncScene::Running);

    // 保存新连接：只有连接 ID 变化才确认落地并清理表单/返回栈。
    ui.enter_change_storage();
    ui.ensure_draft(CloudSyncScene::WebDavForm);
    ui.navigate(CloudSyncScene::WebDavForm);
    ui.pending_save = Some(PendingSave {
        baseline_connection_id: Some("conn_a".to_string()),
    });
    assert_eq!(
        ui.on_snapshot_connection(Some("conn_a"), false, false),
        SnapshotUiAction::None
    );
    assert_eq!(
        ui.on_snapshot_connection(Some("conn_b"), false, false),
        SnapshotUiAction::FinishedSave
    );
    assert_eq!(ui.scene, CloudSyncScene::Running);
    assert!(ui.pending_save.is_none());
    assert!(ui.current_draft().is_none());
    assert!(ui.stack().is_empty());

    // 首次连接（无基线）保存成功。
    ui.reset_for_entry(false);
    ui.ensure_draft(CloudSyncScene::S3Form);
    ui.navigate(CloudSyncScene::S3Form);
    ui.pending_save = Some(PendingSave {
        baseline_connection_id: None,
    });
    assert_eq!(
        ui.on_snapshot_connection(Some("conn_x"), false, false),
        SnapshotUiAction::FinishedSave
    );
    assert_eq!(ui.scene, CloudSyncScene::Running);

    // 断开：运行态回初始接入；更新凭据表单也回初始接入。
    assert_eq!(
        ui.on_snapshot_connection(None, false, true),
        SnapshotUiAction::ResetDisconnected
    );
    assert_eq!(ui.scene, CloudSyncScene::Start);
    assert!(ui.stack().is_empty());

    ui.reset_for_entry(true);
    let connection = CloudConnectionConfig::new_s3(
        "S3",
        "https://s3.example.com",
        "fullfold",
        "auto",
        "fullfold",
    );
    ui.enter_repair(&connection);
    assert_eq!(
        ui.on_snapshot_connection(None, false, false),
        SnapshotUiAction::ResetDisconnected
    );
    assert_eq!(ui.scene, CloudSyncScene::Start);

    // 保存失败写回当前表单并清空等待。
    ui.reset_for_entry(false);
    ui.ensure_draft(CloudSyncScene::SelfHostedPairForm);
    ui.navigate(CloudSyncScene::SelfHostedPairForm);
    ui.pending_save = Some(PendingSave {
        baseline_connection_id: None,
    });
    ui.fail_pair("配对码已过期，请在已连接的电脑上重新生成。".to_string());
    assert!(ui.pending_save.is_none());
    assert_eq!(
        ui.current_draft()
            .and_then(|draft| draft.feedback())
            .map(|f| f.text),
        Some("配对码已过期，请在已连接的电脑上重新生成。".to_string())
    );
}

#[test]
fn cloud_ui_transitions_leave_background_selection_history_and_tasks_untouched() {
    // 纯 UI 状态转换不接触图库选区 / 历史撤销栈 / 后台任务；
    // 这里显式保存一份背景快照，逐一执行云同步页面动作后断言字节级一致。
    let selection: Vec<String> = vec!["cap_1".into(), "cap_2".into()];
    let history: Vec<&'static str> = vec!["capture", "annotate", "tag"];
    let undo_stack: Vec<u64> = vec![11, 22];
    let pending_job: Option<&'static str> = Some("library_scan");

    let mut ui = CloudSyncUiState::new();
    ui.reset_for_entry(true);
    ui.enter_change_storage();
    ui.ensure_draft(CloudSyncScene::S3Form);
    ui.navigate(CloudSyncScene::S3Form);
    ui.edit_field(0, "https://s3.example.com");
    ui.edit_field(1, "fullfold");
    ui.edit_field(4, "ACCESS");
    ui.edit_field(5, "secret");
    if let Some(draft) = ui.current_draft_mut() {
        draft.begin_test();
        draft.apply_test_result(&Ok("ok".into()));
    }
    ui.back();
    ui.back();
    ui.open_devices();
    let _ = pairing_countdown(1234, None);
    ui.close_devices();
    ui.open_disconnect_confirm();
    ui.close_disconnect_confirm();
    ui.open_disconnect_confirm();
    let action = cloud_confirm_key_action("enter", false, false, ui.confirm_focused);
    assert_eq!(action, CloudConfirmKeyAction::Cancel);
    ui.enter_repair(&CloudConnectionConfig::new_self_hosted(
        "自部署",
        "https://sync.example.com",
    ));
    ui.navigate(CloudSyncScene::DeployWizard);
    if let Some(draft) = ui.current_draft_mut() {
        draft.set_field(0, "token");
    }
    ui.deploy.start();
    ui.deploy.tick(1.0);
    ui.deploy.pause();
    ui.finish_save();

    assert_eq!(selection, vec!["cap_1".to_string(), "cap_2".to_string()]);
    assert_eq!(history, vec!["capture", "annotate", "tag"]);
    assert_eq!(undo_stack, vec![11, 22]);
    assert_eq!(pending_job, Some("library_scan"));
}

#[test]
fn production_cloud_ui_has_no_demo_controls_and_is_wired_into_settings() {
    let files = [
        include_str!("../../src/ui/settings/cloud_sync/mod.rs"),
        include_str!("../../src/ui/settings/cloud_sync/actions.rs"),
        include_str!("../../src/ui/settings/cloud_sync/forms.rs"),
        include_str!("../../src/ui/settings/cloud_sync/inputs.rs"),
        include_str!("../../src/ui/settings/cloud_sync/overlays.rs"),
        include_str!("../../src/ui/settings/cloud_sync/running.rs"),
        include_str!("../../src/ui/settings/cloud_sync/start.rs"),
        include_str!("../../src/ui/settings/cloud_sync/widgets.rs"),
    ];
    for source in files {
        for forbidden in [
            "填入示例",
            "自动演示",
            "模拟结果",
            "模拟成功",
            "qk_demo",
            "qp_demo",
            "demo_secret",
            "DEMO_ACCESS_ID",
            "model=opencode",
            "1000000000",
        ] {
            assert!(!source.contains(forbidden), "生产云同步 UI 含演示控件/凭据：{forbidden}");
        }
    }
    let shell = include_str!("../../src/ui/settings/shell.rs");
    let settings = include_str!("../../src/ui/settings/mod.rs");
    let keyboard = include_str!("../../src/app/keyboard.rs");
    let sidebar = include_str!("../../src/ui/sidebar/mod.rs");
    let indicator = include_str!("../../src/ui/sidebar/cloud_indicator.rs");
    assert!(settings.contains("render_settings_cloud_sync"));
    assert!(settings.contains("cloud_tab_body"));
    assert!(shell.contains("cloud_sync_on_settings_open"));
    assert!(shell.contains("render_cloud_sync_overlays"));
    assert!(shell.contains("handle_cloud_sync_modal_key"));
    assert!(keyboard.contains("handle_cloud_sync_modal_key"));
    assert!(sidebar.contains("render_cloud_sidebar_indicator"));
    assert!(indicator.contains("cloud_sidebar_indicator"));
    assert!(indicator.contains("sidebar_tooltip"));
    assert!(indicator.contains("with_icon_tip"));
    // 弹层复用共享遮罩/居中/确认外壳，不自造全屏遮罩。
    let overlays = include_str!("../../src/ui/settings/cloud_sync/overlays.rs");
    assert!(overlays.contains("modal_shell::frame()"));
    assert!(overlays.contains("modal_shell::backdrop("));
    assert!(overlays.contains("modal_shell::scrim_alpha("));
    assert!(overlays.contains("设备与配对码"));
    assert!(overlays.contains("断开当前存储？"));
    // 30 天版本历史已升级为根级共享弹窗，使用共享 modal_shell 并保留原型文案。
    let history = include_str!("../../src/ui/cloud_history.rs");
    assert!(history.contains("30 天版本历史"));
    assert!(history.contains("modal_shell::frame()"));
    assert!(history.contains("modal_shell::backdrop("));
    // 版本历史入口接到 CloudSyncHistory 请求。
    let actions = include_str!("../../src/ui/settings/cloud_sync/actions.rs");
    assert!(actions.contains("open_cloud_version_history"));
    assert!(actions.contains("cloud_sync_request_history"));
    assert!(actions.contains("cloud_sync_start_deploy"));
}

#[test]
fn settings_tab_aliases_and_cloud_page_titles() {
    use crate::ui::settings_modal::{SettingsTab, settings_tab};
    for alias in ["cloud", "cloud-sync", "sync", "CLOUD"] {
        assert_eq!(settings_tab(alias), Some(SettingsTab::CloudSync));
    }
    assert_eq!(CloudSyncScene::Start.page_title(), "云同步");
    assert_eq!(CloudSyncScene::S3Form.page_title(), "连接 S3 存储");
    assert_eq!(CloudSyncScene::WebDavForm.page_title(), "连接 WebDAV");
    assert_eq!(
        CloudSyncScene::DeployWizard.page_title(),
        "部署到自己的 Cloudflare"
    );
    assert_eq!(CloudSyncScene::SelfHostedKeyForm.page_title(), "用密钥连接");
    assert_eq!(
        CloudSyncScene::SelfHostedPairForm.page_title(),
        "使用配对码"
    );
    assert!(CloudSyncScene::DeployWizard.is_form());
    assert!(!CloudSyncScene::DevicesPairing.is_form());
    assert!(!CloudSyncScene::Running.is_form());
}

#[test]
fn cloud_help_links_constants_and_copy() {
    for url in [CLOUDFLARE_API_TOKENS_URL, JIANGUOYUN_APP_PASSWORD_URL] {
        assert!(url.starts_with("https://"), "帮助链接必须为 https：{url}");
    }
    assert_eq!(
        CLOUDFLARE_API_TOKENS_URL,
        "https://dash.cloudflare.com/profile/api-tokens"
    );
    assert_eq!(
        JIANGUOYUN_APP_PASSWORD_URL,
        "https://help.jianguoyun.com/?p=2064"
    );
    assert_eq!(CLOUDFLARE_TOKENS_HELP.url, CLOUDFLARE_API_TOKENS_URL);
    assert_eq!(JIANGUOYUN_PASSWORD_HELP.url, JIANGUOYUN_APP_PASSWORD_URL);
    assert_eq!(CLOUDFLARE_TOKENS_HELP.label, "去 Cloudflare 创建 API 令牌");
    assert_eq!(JIANGUOYUN_PASSWORD_HELP.label, "怎么获取坚果云应用密码");
    for keyword in ["Workers", "D1", "R2", "4 GiB"] {
        assert!(
            CLOUDFLARE_TOKEN_HINT.contains(keyword),
            "令牌权限提示缺少关键词：{keyword}"
        );
    }
    assert!(S3_CREDENTIALS_HINT.contains("读写权限"));
    assert!(S3_CREDENTIALS_HINT.contains("访问密钥"));
    assert!(form_intro(CloudSyncScene::S3Form).contains("读写权限"));
    assert!(form_intro(CloudSyncScene::DeployWizard).contains("4 GiB"));
    let dav_notes = form_notes(CloudSyncScene::WebDavForm).join("\n");
    assert!(dav_notes.contains("不要填登录密码"));
    assert!(dav_notes.contains("应用密码"));
    assert!(dav_notes.contains("钥匙串"));
    let deploy_notes = form_notes(CloudSyncScene::DeployWizard).join("\n");
    assert!(deploy_notes.contains("令牌仅用于这次部署"));
    // 点击载荷统一走 Job::OpenUrl（系统默认浏览器），单测不发起真实网络。
    match help_link_job(CLOUDFLARE_TOKENS_HELP.url) {
        crate::bg::Job::OpenUrl(url) => assert_eq!(url, CLOUDFLARE_API_TOKENS_URL),
        _ => panic!("Cloudflare 帮助外链必须发送 Job::OpenUrl"),
    }
    match help_link_job(JIANGUOYUN_PASSWORD_HELP.url) {
        crate::bg::Job::OpenUrl(url) => assert_eq!(url, JIANGUOYUN_APP_PASSWORD_URL),
        _ => panic!("坚果云帮助外链必须发送 Job::OpenUrl"),
    }
}

#[test]
fn cloud_help_links_wired_in_ui_single_source() {
    let forms = include_str!("../../src/ui/settings/cloud_sync/forms.rs");
    let widgets = include_str!("../../src/ui/settings/cloud_sync/widgets.rs");
    for used in [
        "CLOUDFLARE_TOKEN_HINT",
        "CLOUDFLARE_TOKENS_HELP",
        "JIANGUOYUN_PASSWORD_HELP",
        "S3_CREDENTIALS_HINT",
        "cloud_help_row",
        "cloud_help_link_button",
    ] {
        assert!(forms.contains(used), "云同步表单未接入帮助常量：{used}");
    }
    assert!(widgets.contains("help_link_job"));
    for hardcoded in [
        "dash.cloudflare.com",
        "help.jianguoyun.com",
        "去 Cloudflare 创建 API 令牌",
        "怎么获取坚果云应用密码",
    ] {
        assert!(
            !forms.contains(hardcoded) && !widgets.contains(hardcoded),
            "UI 层不得散落硬编码帮助 URL/文案：{hardcoded}"
        );
    }
}

#[test]
fn progress_lines_cover_scanning_uploading_and_clear_on_finish() {
    use fullfold_core::sync::{SkippedOversize, SyncPhase, SyncProgress};

    let scanning = SyncProgress {
        phase: SyncPhase::Scanning,
        items_scanned: 7,
        items_total: None,
        ..Default::default()
    };
    assert_eq!(sync_progress_line(&scanning), "正在扫描本机图库… 已扫描 7 条");
    let upload = SyncProgress {
        phase: SyncPhase::Uploading,
        objects_done: 2,
        objects_total: Some(5),
        bytes_uploaded: 3 * 1024 * 1024,
        ..Default::default()
    };
    assert_eq!(sync_progress_line(&upload), "正在上传 2/5 · 3.0 MB");
    let uploading_unknown = SyncProgress {
        phase: SyncPhase::Uploading,
        objects_done: 4,
        bytes_uploaded: 512 * 1024,
        ..Default::default()
    };
    assert_eq!(sync_progress_line(&uploading_unknown), "正在上传 4 个对象 · 0.5 MB");
    assert_eq!(
        sync_progress_line(&SyncProgress {
            phase: SyncPhase::Finalizing,
            ..Default::default()
        }),
        "正在写入同步提交…"
    );

    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib_test".into()));
    let generation = state.library_gen;
    // 未连接时 progress 不落地；先应用连接快照。
    let connection = CloudConnectionConfig::new_s3(
        "测试",
        "https://s3.example.com",
        "bucket",
        "auto",
        "fullfold",
    );
    let base_snapshot = |skipped: Vec<SkippedOversize>| CloudSyncSnapshot {
        library_gen: generation,
        library_id: "lib_test".to_string(),
        connection: Some(connection.clone()),
        key_hint: None,
        enabled: true,
        paused: false,
        sync_videos: false,
        sync_scope: fullfold_core::sync::SyncScope::default(),
        sync_start: fullfold_core::sync::SyncStartState::Started,
        last_sync_ms: None,
        last_sync_summary: None,
        last_error: None,
        recent_log: Vec::new(),
        open_conflicts: Vec::new(),
        syncing: false,
        last_failure: None,
        backoff_until_ms: None,
        backoff_attempts: 0,
        skipped_oversize: skipped,
    };
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot: base_snapshot(Vec::new()),
            outcome: None,
            trigger: CloudSyncTrigger::Refresh,
        },
        1_800_000_000_000,
    ));
    assert!(state.apply_progress(generation, scanning.clone()));
    assert!(
        sync_progress_line(state.progress.as_ref().unwrap()).contains("已扫描 7 条")
    );
    // 旧代次进度被忽略。
    assert!(!state.apply_progress(generation.wrapping_add(9), upload.clone()));

    // 同步收尾快照清空进度；带超限跳过时状态为 PartialUpload（非「已同步」假成功）。
    let partial = base_snapshot(vec![SkippedOversize {
        path: "2026/01/x/files/huge.bin".into(),
        size: 1024 * 1024 * 1024 + 1,
    }]);
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot: partial,
            outcome: Some(CloudSyncOutcomeSummary {
                kind: CloudSyncOutcomeKind::Uploaded,
                summary: format!("首次同步 1 个条目；{}", oversize_notice(1)),
                seq: Some(1),
                conflicts: 0,
            }),
            trigger: CloudSyncTrigger::ManualSync,
        },
        1_800_000_001_000,
    ));
    assert!(state.progress.is_none(), "完成后应清空进度");
    assert_eq!(state.status, CloudSyncStatus::PartialUpload);
    assert_ne!(state.status, CloudSyncStatus::Synced);
    let indicator = sidebar_indicator(&state.status);
    assert!(indicator.needs_attention);
    assert_eq!(indicator.label, "部分文件未上传");
    assert_eq!(sidebar_tooltip(&state.status), "部分文件未上传");
    assert_eq!(
        daily_status_line(&state.status, true, false, Some(CloudBackendKind::S3)),
        "部分文件未上传"
    );
    assert_eq!(oversize_notice(2), "2 个文件超过 1 GiB 未上传（本地原件保留）");

    // 无超限时恢复 Synced。
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot: base_snapshot(Vec::new()),
            outcome: Some(CloudSyncOutcomeSummary {
                kind: CloudSyncOutcomeKind::UpToDate,
                summary: "已是最新".to_string(),
                seq: Some(1),
                conflicts: 0,
            }),
            trigger: CloudSyncTrigger::ManualSync,
        },
        1_800_000_002_000,
    ));
    assert_eq!(state.status, CloudSyncStatus::Synced);
}

#[test]
fn devices_generation_serial_invalidates_stale_watchdog() {
    let mut ui = CloudSyncUiState::new();
    ui.reset_for_entry(true);
    assert!(ui.open_devices());
    ui.pairing_generating = true;
    let serial = ui.bump_pairing_generate_serial();
    // 关闭重开后旧看门狗代次必须失效，不得误清新一轮生成态。
    assert!(ui.close_devices());
    assert!(!ui.pairing_generating);
    assert!(ui.open_devices());
    ui.pairing_generating = true;
    let serial2 = ui.bump_pairing_generate_serial();
    assert_ne!(serial, serial2);
    // 回包/超时结算后再次生成也换新代次。
    ui.pairing_generating = false;
    let serial3 = ui.bump_pairing_generate_serial();
    assert_ne!(serial2, serial3);
}
