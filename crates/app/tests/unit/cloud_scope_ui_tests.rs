//! 第二批界面：首次连接先选同步范围（容量条/默认勾选/未知与不足/稍后设置/显式开始/
//! 进度与暂停恢复/超限提示/各入口统一待选）与部署页同屏修订的纯状态回归。

use crate::state::cloud_sync::*;

const MB: u64 = 1024 * 1024;

fn sample_inventory() -> ScopeInventory {
    ScopeInventory {
        images: ScopeCategoryStats {
            count: 1284,
            bytes: 2300 * MB,
        },
        clips: ScopeCategoryStats {
            count: 312,
            bytes: 86 * MB,
        },
        videos: ScopeCategoryStats {
            count: 12,
            bytes: 1800 * MB,
        },
    }
}

fn sample_quota() -> CloudQuota {
    // 与定稿原型一致：已用 1.5 GB / 上限 5 GB → 可用 3.5 GB。
    CloudQuota::Known {
        used_bytes: 1500 * MB,
        total_bytes: 5000 * MB,
    }
}

#[test]
fn defaults_are_images_and_clips_on_videos_off_and_copy_matches_prototype() {
    let selection = ScopeSelection::default();
    assert!(selection.images && selection.clips && !selection.videos);
    assert_eq!(selection.count(), 2);
    assert_eq!(selection.label(), "图像、剪藏");

    let eval = evaluate_scope(selection, sample_inventory(), sample_quota());
    assert_eq!(eval.selected_count, 1596);
    assert_eq!(eval.selected_bytes, 2386 * MB);
    assert_eq!(eval.total_label, "可用 3.5 GB");
    assert_eq!(eval.count_label, "已选 1,596 项");
    assert_eq!(eval.used_label, "已用 1.5 GB / 5 GB");
    assert_eq!(eval.expected_label, "预计上传 2.39 GB");
    assert_eq!(eval.hint, "同步后预计还剩 1.11 GB。");
    assert!(eval.can_start && !eval.warn && !eval.unknown && !eval.empty);
    assert!(!eval.show_fix);
    assert!((eval.used_fraction - 0.3).abs() < 0.001);
    assert!((eval.estimate_fraction - 2386.0 / 5000.0).abs() < 0.001);

    assert_eq!(format_scope_size(86 * MB), "86 MB");
    assert_eq!(format_scope_size(2300 * MB), "2.3 GB");
    assert_eq!(format_scope_size(1800 * MB), "1.8 GB");
    assert_eq!(format_scope_size(686 * MB), "686 MB");
    assert_eq!(format_scope_count(1284), "1,284");
    assert_eq!(format_scope_count(0), "0");
}

#[test]
fn unknown_quota_warns_allows_manual_start_and_can_refresh() {
    let mut scope = CloudScopeState::begin_pending();
    scope.apply_inventory(sample_inventory());
    scope.apply_quota(CloudQuota::Unknown);
    let eval = scope.evaluation();
    assert!(eval.unknown && !eval.warn);
    assert!(eval.can_start, "容量未知时提示后可手动开始");
    assert_eq!(eval.total_label, "容量未知");
    assert_eq!(eval.used_label, "未获取到配额");
    assert_eq!(eval.hint, SCOPE_HINT_UNKNOWN);
    assert!(eval.show_fix);
    assert_eq!(eval.fix_label, "重新获取");
    assert_eq!((eval.used_fraction, eval.estimate_fraction), (0.0, 0.0));

    assert_eq!(scope.fix(), ScopeFixOutcome::RefreshQuota);
    assert!(scope.loading_quota);
    scope.apply_quota(sample_quota());
    assert!(!scope.loading_quota);
    assert!(!scope.evaluation().unknown);

    let started = scope.start().expect("未知容量也可开始");
    assert_eq!(started, ScopeSelection::default());
    assert!(scope.started());
}

#[test]
fn over_quota_blocks_start_and_fix_drops_videos() {
    let mut scope = CloudScopeState::begin_pending();
    scope.apply_inventory(sample_inventory());
    scope.apply_quota(sample_quota());
    assert!(scope.toggle(ScopeCategory::Videos));
    let eval = scope.evaluation();
    assert!(eval.warn && !eval.can_start);
    assert_eq!(eval.over_by, Some(686 * MB));
    assert_eq!(
        eval.hint,
        "云端还差 686 MB。请减少同步内容或释放云端空间。"
    );
    assert_eq!(eval.fix_label, "取消选择视频");
    assert!(scope.start().is_none(), "容量不足不得开始");
    assert_eq!(scope.fix(), ScopeFixOutcome::DroppedVideos);
    assert!(!scope.selection.videos);
    assert!(scope.evaluation().can_start);
    assert!(
        !scope.evaluation().show_fix,
        "视频已关仍超限不得再显示无效的取消选择视频按钮"
    );
    assert_eq!(scope.evaluation().fix_label, "");
}

#[test]
fn empty_selection_blocks_start_without_fix_button() {
    let mut scope = CloudScopeState::begin_pending();
    scope.apply_inventory(sample_inventory());
    scope.apply_quota(sample_quota());
    assert!(scope.toggle(ScopeCategory::Images));
    assert!(scope.toggle(ScopeCategory::Clips));
    let eval = scope.evaluation();
    assert!(eval.empty && !eval.can_start && !eval.show_fix);
    assert_eq!(eval.hint, SCOPE_HINT_EMPTY);
    assert!(scope.start().is_none());
    assert_eq!(scope.fix(), ScopeFixOutcome::Noop);
}

#[test]
fn defer_remembers_selection_and_restart_never_auto_starts() {
    let mut scope = CloudScopeState::begin_pending();
    scope.apply_inventory(sample_inventory());
    scope.apply_quota(sample_quota());
    assert!(scope.toggle(ScopeCategory::Videos));
    assert!(scope.defer());
    assert!(scope.deferred());
    assert!(!scope.started());
    assert_eq!(scope.entry_scene(), CloudSyncScene::ScopeDeferred);
    assert!(!scope.toggle(ScopeCategory::Clips), "稍后设置页不直接改勾选");
    assert!(scope.start().is_none(), "稍后设置不得被自动开始");
    assert_eq!(scope.selection.label(), "图像、剪藏、视频");

    // 重启恢复：勾选保留、仍为稍后状态、仍不自动传。
    let mut restored = CloudScopeState::restore(scope.selection, false, true, false);
    assert!(restored.deferred() && !restored.started());
    assert_eq!(restored.selection, scope.selection);
    assert_eq!(restored.entry_scene(), CloudSyncScene::ScopeDeferred);
    assert!(restored.start().is_some(), "用户显式返回并开始才启动");
    assert!(restored.started());
}

#[test]
fn all_connection_entry_points_enter_scope_choose_uniformly() {
    // 直接保存（S3 / WebDAV / 自部署密钥）与配对均先写 pending_save，快照确认后走 finish_save。
    for scene in [
        CloudSyncScene::S3Form,
        CloudSyncScene::WebDavForm,
        CloudSyncScene::SelfHostedKeyForm,
        CloudSyncScene::SelfHostedPairForm,
    ] {
        let mut ui = CloudSyncUiState::new();
        ui.reset_for_entry(false);
        ui.ensure_draft(scene);
        ui.navigate(scene);
        ui.pending_save = Some(PendingSave {
            baseline_connection_id: None,
        });
        assert_eq!(
            ui.on_snapshot_connection(Some("conn_new"), false, false),
            SnapshotUiAction::FinishedSave,
            "{scene:?}"
        );
        assert_eq!(ui.scene, CloudSyncScene::ScopeChoose, "{scene:?}");
        assert_eq!(ui.scene.page_title(), "选择同步范围");
    }
    // 部署完成路径直接调用 finish_save，同样进入选择页而非运行态。
    let mut ui = CloudSyncUiState::new();
    ui.reset_for_entry(false);
    ui.ensure_draft(CloudSyncScene::DeployWizard);
    ui.navigate(CloudSyncScene::DeployWizard);
    ui.finish_save();
    assert_eq!(ui.scene, CloudSyncScene::ScopeChoose);
}

#[test]
fn legacy_connected_library_enters_running_without_forced_choice() {
    let legacy = CloudScopeState::legacy();
    assert!(legacy.started() && legacy.first_sync_completed);
    assert_eq!(legacy.entry_scene(), CloudSyncScene::Running);
    let mut ui = CloudSyncUiState::new();
    ui.reset_for_entry_with_scope(true, &legacy);
    assert_eq!(ui.scene, CloudSyncScene::Running, "旧库升级不被强制打断");

    // 已开始且已完成首次同步后重新进入设置仍为运行态。
    let done = CloudScopeState::restore(ScopeSelection::default(), true, false, true);
    ui.reset_for_entry_with_scope(true, &done);
    assert_eq!(ui.scene, CloudSyncScene::Running);

    // 保存新连接（替换旧连接）则进入待选，不继承已开始态。
    let pending = CloudScopeState::begin_pending();
    ui.reset_for_entry_with_scope(true, &pending);
    assert_eq!(ui.scene, CloudSyncScene::ScopeChoose);
}

#[test]
fn snapshot_scope_fields_drive_choosing_deferred_started_and_legacy_upgrade() {
    use fullfold_core::sync::{SyncCapacity, SyncScope, SyncStartState};
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib_test".into()));
    let generation = state.library_gen;
    let connection = CloudConnectionConfig::new_s3(
        "S3",
        "https://s3.example.com",
        "bucket",
        "auto",
        "fullfold",
    );
    let snapshot = |conn: Option<CloudConnectionConfig>,
                    scope: SyncScope,
                    start: SyncStartState,
                    last_sync_ms: Option<i64>| CloudSyncSnapshot {
        library_gen: generation,
        library_id: "lib_test".to_string(),
        connection: conn,
        key_hint: None,
        enabled: true,
        paused: false,
        sync_videos: scope.videos,
        sync_scope: scope,
        sync_start: start,
        last_sync_ms,
        last_sync_summary: None,
        last_error: None,
        recent_log: Vec::new(),
        open_conflicts: Vec::new(),
        syncing: false,
        last_failure: None,
        backoff_until_ms: None,
        backoff_attempts: 0,
        skipped_oversize: Vec::new(),
    };
    // 旧库升级：状态层持久化 sync_start=Started（缺字段迁移），刷新后保持运行态不打断。
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot: snapshot(
                Some(connection.clone()),
                SyncScope::default(),
                SyncStartState::Started,
                Some(1_800_000_000_000),
            ),
            outcome: None,
            trigger: CloudSyncTrigger::Refresh,
        },
        1_800_000_000_000,
    ));
    let view = state.scope_view();
    assert!(view.started() && view.first_sync_completed);
    assert_eq!(view.entry_scene(), CloudSyncScene::Running);

    // 新连接保存：底层持久化 NotStarted + 默认范围（图像/剪藏开、视频关）。
    let webdav = CloudConnectionConfig::new_webdav(
        "WebDAV",
        "https://dav.example.com/dav",
        "/Fullfold",
    );
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot: snapshot(
                Some(webdav.clone()),
                SyncScope::default(),
                SyncStartState::NotStarted,
                None,
            ),
            outcome: None,
            trigger: CloudSyncTrigger::SaveConnection,
        },
        1_800_000_001_000,
    ));
    let view = state.scope_view();
    assert_eq!(view.phase, ScopeFlowPhase::Choosing);
    assert!(view.selection.images && view.selection.clips);
    assert!(!view.selection.videos);
    assert!(!view.first_sync_completed);
    assert_eq!(view.entry_scene(), CloudSyncScene::ScopeChoose);
    assert!(!state.can_manual_sync() && !state.can_auto_request(1_800_000_001_000));

    // 稍后设置：底层 Deferred 持久化，重启后仍为稍后页且不自动开始。
    let picked = SyncScope {
        images: true,
        clips: true,
        videos: true,
    };
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot: snapshot(
                Some(webdav.clone()),
                picked,
                SyncStartState::Deferred,
                None,
            ),
            outcome: None,
            trigger: CloudSyncTrigger::SetOptions,
        },
        1_800_000_002_000,
    ));
    let deferred_view = state.scope_view();
    assert!(deferred_view.deferred() && !deferred_view.started());
    assert_eq!(deferred_view.selection, picked);
    assert_eq!(deferred_view.entry_scene(), CloudSyncScene::ScopeDeferred);
    let mut ui = CloudSyncUiState::new();
    ui.reset_for_entry_with_scope(true, &deferred_view);
    assert_eq!(ui.scene, CloudSyncScene::ScopeDeferred);
    assert!(!state.can_manual_sync(), "稍后设置未开始前不可同步");

    // 显式开始：底层 Started 落地后进入运行态并允许同步，首次同步未完成。
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot: snapshot(Some(webdav.clone()), SyncScope::default(), SyncStartState::Started, None),
            outcome: None,
            trigger: CloudSyncTrigger::SetOptions,
        },
        1_800_000_003_000,
    ));
    let started_view = state.scope_view();
    assert!(started_view.started() && !started_view.first_sync_completed);
    assert_eq!(started_view.entry_scene(), CloudSyncScene::Running);
    state.syncing = false;
    assert!(state.can_manual_sync(), "Started 后放行同步");

    // 容量回包：真实本地统计 + 预计上传 + 云端已用未知/仅已用/已知上限。
    let usage = fullfold_core::sync::ScopeUsage {
        images: fullfold_core::sync::CategoryUsage {
            count: 1284,
            bytes: 2300 * MB,
        },
        clips: fullfold_core::sync::CategoryUsage {
            count: 312,
            bytes: 86 * MB,
        },
        videos: fullfold_core::sync::CategoryUsage {
            count: 12,
            bytes: 1800 * MB,
        },
    };
    let capacity = |scope: SyncScope, used: Option<u64>, limit: Option<u64>, est: u64| SyncCapacity {
        scope,
        usage,
        selected_bytes: usage.selected_bytes(&scope),
        estimated_upload_bytes: est,
        cloud_used_bytes: used,
        cloud_limit_bytes: limit,
    };
    state.capacity_loading = true;
    assert!(state.apply_capacity(generation, Ok(capacity(SyncScope::default(), None, None, 2386 * MB))));
    let view = state.scope_view();
    assert!(!view.loading_quota);
    assert_eq!(view.quota, CloudQuota::Unknown);
    let eval = view.evaluation();
    assert!(eval.unknown && eval.can_start && eval.hint == SCOPE_HINT_UNKNOWN);
    assert_eq!(eval.count_label, "已选 1,596 项");
    assert_eq!(eval.selected_bytes, 2386 * MB);
    assert_eq!(eval.expected_label, "预计上传 2.39 GB");

    assert!(state.apply_capacity(generation, Ok(capacity(SyncScope::default(), Some(1500 * MB), None, 2386 * MB))));
    let eval = state.scope_view().evaluation();
    assert!(eval.unknown && eval.can_start);
    assert_eq!(eval.used_label, "已用 1.5 GB");
    assert_eq!(eval.total_label, "容量未知");

    assert!(state.apply_capacity(
        generation,
        Ok(capacity(SyncScope::default(), Some(1500 * MB), Some(5000 * MB), 2386 * MB)),
    ));
    let eval = state.scope_view().evaluation();
    assert!(!eval.unknown && !eval.warn && eval.can_start);
    assert_eq!(eval.total_label, "可用 3.5 GB");
    assert_eq!(eval.used_label, "已用 1.5 GB / 5 GB");
    assert_eq!(eval.hint, "同步后预计还剩 1.11 GB。");

    // 旧代次容量回包被忽略；失败回包保留旧容量、不冒充 0。
    assert!(!state.apply_capacity(generation.wrapping_add(1), Ok(capacity(SyncScope::default(), None, None, 0))));
    assert!(state.capacity.is_some());
    assert!(state.apply_capacity(generation, Err("离线".into())));
    assert!(state.capacity.is_some());

    // 回包 scope 与当前勾选不一致时预计上传不串用（回落本地所选字节）。
    state.set_local_scope(picked);
    let eval = state.scope_view().evaluation();
    assert_eq!(eval.count_label, "已选 1,608 项");
    assert_eq!(eval.expected_label, "预计上传 4.19 GB");

    // 运行态调整成全不选：底层 fail-closed 回落 NotStarted，UI 按门退回选择页。
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot: snapshot(
                Some(webdav.clone()),
                SyncScope {
                    images: false,
                    clips: false,
                    videos: false,
                },
                SyncStartState::NotStarted,
                None,
            ),
            outcome: None,
            trigger: CloudSyncTrigger::SetOptions,
        },
        1_800_000_003_500,
    ));
    let empty_view = state.scope_view();
    assert_eq!(empty_view.phase, ScopeFlowPhase::Choosing);
    assert!(empty_view.evaluation().empty && !empty_view.evaluation().can_start);
    assert_eq!(empty_view.evaluation().hint, SCOPE_HINT_EMPTY);
    let mut ui = CloudSyncUiState::new();
    ui.reset_for_entry(true);
    assert_eq!(ui.scene, CloudSyncScene::Running);
    assert!(ui.apply_scope_gate(true, &empty_view));
    assert_eq!(ui.scene, CloudSyncScene::ScopeChoose);

    // 断开后回到未开始默认。
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot: snapshot(None, SyncScope::default(), SyncStartState::NotStarted, None),
            outcome: None,
            trigger: CloudSyncTrigger::Disconnect,
        },
        1_800_000_004_000,
    ));
    assert_eq!(state.scope_view().phase, ScopeFlowPhase::Choosing);
    assert!(!state.connected());
}

#[test]
fn first_sync_progress_pause_resume_blocked_and_oversize_mapping() {
    use fullfold_core::sync::{SyncPhase, SyncProgress};
    let selection = ScopeSelection::default();
    let inventory = Some(sample_inventory());
    let total_bytes = 2386 * MB;

    // 扫描阶段：0%，显示已扫描。
    let scanning = SyncProgress {
        phase: SyncPhase::Scanning,
        items_scanned: 40,
        items_total: Some(1596),
        bytes_scanned: 120 * MB,
        bytes_total: Some(total_bytes),
        ..Default::default()
    };
    let view = scope_run_view(selection, inventory, Some(&scanning), false, false, false, "WebDAV", 0);
    assert_eq!(view.phase, "正在扫描图库");
    assert_eq!(view.percent, 0);
    assert_eq!(view.scanned_label, "40 / 1,596 项");
    assert_eq!(view.pause_label, Some("暂停同步"));
    assert!(!view.pause_primary);

    // 上传阶段：真实字节比例 47.8%。
    let uploading = SyncProgress {
        phase: SyncPhase::Uploading,
        items_scanned: 1596,
        items_total: Some(1596),
        objects_done: 39,
        objects_total: Some(82),
        bytes_uploaded: (total_bytes as f64 * 0.478) as u64,
        bytes_upload_total: Some(total_bytes),
        ..Default::default()
    };
    let view = scope_run_view(selection, inventory, Some(&uploading), false, false, false, "WebDAV", 0);
    assert_eq!(view.phase, "正在上传");
    assert_eq!(view.percent, 47);
    assert_eq!(view.uploaded_label, "39 / 82 个对象");
    assert!(view.bytes_label.starts_with("已上传 1.14 GB / 2.39 GB"));
    assert_eq!(view.status, SCOPE_RUNNING_NOTE);

    // 暂停：保留进度、按钮变主按钮「继续同步」。
    let paused = scope_run_view(selection, inventory, Some(&uploading), true, false, false, "WebDAV", 0);
    assert!(paused.phase.starts_with("已暂停 · 正在上传"));
    assert_eq!(paused.status, SCOPE_PAUSED_NOTE);
    assert_eq!(paused.pause_label, Some("继续同步"));
    assert!(paused.pause_primary);

    // 空间不足：阻塞文案 + 继续按钮，百分比不越 100。
    let blocked = scope_run_view(selection, inventory, Some(&uploading), false, false, true, "WebDAV", 0);
    assert_eq!(blocked.phase, SCOPE_BLOCKED_PHASE);
    assert_eq!(blocked.status, SCOPE_BLOCKED_NOTE);
    assert!(blocked.blocked && blocked.percent <= 99);
    assert_eq!(blocked.pause_label, Some("继续同步"));

    // 超限文件：局部提示，其余继续，不阻断。
    let oversize = scope_run_view(selection, inventory, Some(&uploading), false, false, false, "WebDAV", 2);
    assert_eq!(
        oversize.oversize_note.as_deref(),
        Some(fullfold_core::sync::oversize_notice(2).as_str())
    );
    assert!(!oversize.blocked && oversize.pause_label.is_some());

    // 完成：100% 与完成说明。
    let done = scope_run_view(selection, inventory, None, false, true, false, "WebDAV", 0);
    assert!(done.done && done.percent == 100 && done.fraction == 1.0);
    assert_eq!(done.phase, "同步完成");
    assert_eq!(done.status, "所选内容已同步到 WebDAV。");
    assert_eq!(done.pause_label, None);
}

#[test]
fn running_scope_can_be_adjusted_but_choosing_toggle_does_not_mutate_started() {
    let mut scope = CloudScopeState::begin_pending();
    assert!(scope.start().is_some());
    assert!(!scope.toggle(ScopeCategory::Images), "已开始后待选页不可改");
    assert!(scope.adjust_started(ScopeCategory::Videos, true));
    assert!(scope.selection.videos);
    assert!(!scope.adjust_started(ScopeCategory::Videos, true), "无变化不重复派发");
    assert!(scope.adjust_started(ScopeCategory::Images, false));
    assert!(!scope.selection.images);
    scope.mark_first_sync_complete();
    assert!(scope.first_sync_completed);
}

#[test]
fn deploy_wizard_same_screen_revision_removes_seconds_and_reorders_actions() {
    let forms = include_str!("../../src/ui/settings/cloud_sync/forms.rs");
    let deploy = include_str!("../../src/state/cloud_sync/ui/deploy.rs");
    let scope = include_str!("../../src/ui/settings/cloud_sync/scope.rs");
    assert!(!deploy.contains("已用 {} 秒"), "用户可见秒数文案必须移除");
    assert!(!deploy.contains("progress_label"), "progress_label 已删除");
    assert!(!forms.contains("progress_label"));
    let start_fn = forms
        .find("pub(super) fn render_cloud_deploy_wizard")
        .expect("部署向导渲染函数");
    let body = &forms[start_fn..];
    let token = body.find("let auth_section").expect("令牌行");
    let action = body.find("let action_row").expect("操作组");
    let error = body.find("let error_row").expect("错误行");
    let help = body.find("let help_card").expect("帮助卡");
    let progress = body.find("let progress_header").expect("进度头");
    let steps = body.find("let mut steps").expect("步骤列表");
    assert!(token < action && action < error && error < help && help < progress && progress < steps);
    let action_block = &body[action..error];
    assert!(action_block.contains("mt(px(8.))"), "操作组在令牌行下 8px");
    assert!(action_block.contains("justify_end()"), "操作组靠右");
    assert!(action_block.contains(".child(back)") && action_block.contains(".child(start)"), "返回与主按钮紧邻");
    let error_block = &body[error..help];
    assert!(error_block.contains("justify_end()") == false && error_block.contains("error_row"));
    assert!(!body.contains("cloud_actionbar"), "底部不再重复操作组");
    assert!(body.contains("步骤 {}/3"), "保留当前步骤反馈");
    // 首次选择页复用共享勾选框/按钮/分组原语，不裸写色值、不留私有勾选框样式。
    assert!(scope.contains("checkbox_visual"));
    assert!(!scope.contains("fn scope_checkbox"));
    assert!(!scope.contains("with_hairline_border"));
    assert!(scope.contains("cloud_actionbar"));
    for raw in ["#1d1d1f", "#779bd0", "#c48341", "#f7f7f8"] {
        assert!(!scope.contains(raw), "新 UI 不得裸写色值：{raw}");
    }
}

#[test]
fn scope_actions_wire_real_first_batch_apis_without_bypass_or_todo() {
    let actions = include_str!("../../src/ui/settings/cloud_sync/scope_actions.rs");
    for needed in [
        "cloud_sync_start_sync",
        "cloud_sync_defer_scope",
        "cloud_sync_set_scope",
        "cloud_sync_request_capacity",
        "cloud_sync_toggle_pause",
        "cloud_sync_sync_now",
        "scope_pause_action",
        "show_notice",
    ] {
        assert!(actions.contains(needed), "首个范围动作未接第一批真实 API：{needed}");
    }
    for forbidden in ["TODO", "cloud_sync_toggle_videos", "CloudSyncAutoTick"] {
        assert!(!actions.contains(forbidden), "范围动作不得留占位或绕过门：{forbidden}");
    }
    // 阻塞态「继续同步」走手动重试而非把 paused 取反。
    assert!(actions.contains("ScopePauseAction::RetryNow => self.cloud_sync_sync_now(cx)"));
    // 运行态取消最后一项就地拦截。
    assert!(actions.contains("请至少保留一类同步内容。"));
    let scope_ui = include_str!("../../src/ui/settings/cloud_sync/scope.rs");
    assert!(!scope_ui.contains("TODO"));
    assert!(scope_ui.contains("scope_view()"));
    let app_scope = include_str!("../../src/app/cloud_sync_scope.rs");
    assert!(app_scope.contains("CloudSyncJob::CloudSyncStartScope"));
    assert!(app_scope.contains("CloudSyncJob::CloudSyncDeferScope"));
    assert!(app_scope.contains("CloudSyncJob::CloudSyncCapacity"));
    let model = include_str!("../../src/state/cloud_sync/model.rs");
    assert!(!model.contains("pub scope: CloudScopeState"), "不得另存第二份范围真相");
}

#[test]
fn refresh_snapshot_routes_pending_and_deferred_out_of_running_but_keeps_legacy() {
    let mut ui = CloudSyncUiState::new();
    // 首次刷新把 Start 推进到 Running（既有行为）。
    assert_eq!(
        ui.on_snapshot_connection(Some("conn_a"), true, false),
        SnapshotUiAction::EnterRunning
    );
    assert_eq!(ui.scene, CloudSyncScene::Running);

    // 新连接未开始（NotStarted）重启后被刷新推进 Running：必须改落首次选择页。
    let pending = CloudScopeState::begin_pending();
    assert!(ui.apply_scope_gate(true, &pending));
    assert_eq!(ui.scene, CloudSyncScene::ScopeChoose);
    assert!(!ui.apply_scope_gate(true, &pending), "已修正后不重复改写");

    // 稍后设置（Deferred）落在稍后页。
    let mut deferred = CloudScopeState::begin_pending();
    deferred.defer();
    ui.reset_for_entry(false);
    assert_eq!(
        ui.on_snapshot_connection(Some("conn_b"), true, false),
        SnapshotUiAction::EnterRunning
    );
    assert!(ui.apply_scope_gate(true, &deferred));
    assert_eq!(ui.scene, CloudSyncScene::ScopeDeferred);

    // 旧库/旧状态已开始（Started）：保持运行态，不误显示选择页。
    let legacy = CloudScopeState::legacy();
    let mut ui = CloudSyncUiState::new();
    assert_eq!(
        ui.on_snapshot_connection(Some("conn_old"), true, false),
        SnapshotUiAction::EnterRunning
    );
    assert!(!ui.apply_scope_gate(true, &legacy));
    assert_eq!(ui.scene, CloudSyncScene::Running);

    // 断开/未连接不改写；有返回栈时不抢导航。
    let mut ui = CloudSyncUiState::new();
    ui.navigate(CloudSyncScene::S3Form);
    ui.reset_for_entry(true);
    ui.enter_change_storage();
    assert!(!ui.apply_scope_gate(true, &pending), "返回栈非空不抢导航");
    assert_eq!(ui.scene, CloudSyncScene::Start);
    assert!(!ui.apply_scope_gate(false, &pending));
}

#[test]
fn started_with_empty_selection_is_fail_closed_and_routes_to_scope_choose() {
    use fullfold_core::sync::{SyncScope, SyncStartState};
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib_empty".to_string()));
    let generation = state.library_gen;
    let connection = CloudConnectionConfig::new_webdav(
        "WebDAV",
        "https://dav.example.com/dav",
        "/Fullfold",
    );
    let snapshot = CloudSyncSnapshot {
        library_gen: generation,
        library_id: "lib_empty".to_string(),
        connection: Some(connection),
        key_hint: None,
        enabled: true,
        paused: false,
        sync_videos: false,
        sync_scope: SyncScope {
            images: false,
            clips: false,
            videos: false,
        },
        sync_start: SyncStartState::Started,
        last_sync_ms: Some(1_800_000_000_000),
        last_sync_summary: None,
        last_error: None,
        recent_log: Vec::new(),
        open_conflicts: Vec::new(),
        syncing: false,
        last_failure: None,
        backoff_until_ms: None,
        backoff_attempts: 0,
        skipped_oversize: Vec::new(),
    };
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot,
            outcome: None,
            trigger: CloudSyncTrigger::SetOptions,
        },
        1_800_000_000_000,
    ));
    let view = state.scope_view();
    assert_eq!(view.phase, ScopeFlowPhase::Choosing, "Started+全不选按 fail-closed 落选择页");
    assert!(!view.started() && !view.first_sync_completed);
    assert!(view.evaluation().empty && !view.evaluation().can_start);
    assert_eq!(view.entry_scene(), CloudSyncScene::ScopeChoose);
    assert!(!state.scope_started());
    assert!(!state.can_manual_sync());
    assert!(!state.can_auto_request(1_800_000_000_000));
    assert!(!state.timer_eligible());
    let mut ui = CloudSyncUiState::new();
    ui.reset_for_entry(true);
    assert!(ui.apply_scope_gate(true, &view));
    assert_eq!(ui.scene, CloudSyncScene::ScopeChoose);

    // Deferred + 全不选也不能冒充稍后页。
    let mut deferred_empty = state.scope_view();
    deferred_empty.phase = ScopeFlowPhase::Deferred;
    let snapshot_deferred = CloudSyncSnapshot {
        sync_scope: SyncScope {
            images: false,
            clips: false,
            videos: false,
        },
        sync_start: SyncStartState::Deferred,
        ..CloudSyncSnapshot {
            library_gen: generation,
            library_id: "lib_empty".to_string(),
            connection: Some(CloudConnectionConfig::new_webdav(
                "WebDAV",
                "https://dav.example.com/dav",
                "/Fullfold",
            )),
            key_hint: None,
            enabled: true,
            paused: false,
            sync_videos: false,
            sync_scope: SyncScope::default(),
            sync_start: SyncStartState::NotStarted,
            last_sync_ms: None,
            last_sync_summary: None,
            last_error: None,
            recent_log: Vec::new(),
            open_conflicts: Vec::new(),
            syncing: false,
            last_failure: None,
            backoff_until_ms: None,
            backoff_attempts: 0,
            skipped_oversize: Vec::new(),
        }
    };
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot: snapshot_deferred,
            outcome: None,
            trigger: CloudSyncTrigger::SetOptions,
        },
        1_800_000_001_000,
    ));
    assert_eq!(state.scope_view().phase, ScopeFlowPhase::Choosing);
    assert_eq!(state.scope_view().entry_scene(), CloudSyncScene::ScopeChoose);
}

#[test]
fn used_only_shows_used_and_estimate_with_segmented_meter_and_fix_refreshes() {
    let selection = ScopeSelection::default();
    let inventory = sample_inventory();
    let quota = CloudQuota::UsedOnly {
        used_bytes: 1500 * MB,
    };
    let eval = evaluate_scope_estimated(selection, inventory, quota, Some(2386 * MB));
    assert!(eval.unknown, "上限未知仍按未知态提示，允许手动开始");
    assert!(eval.can_start && !eval.warn && !eval.empty);
    assert_eq!(eval.total_label, "容量未知");
    assert_eq!(eval.used_label, "已用 1.5 GB");
    assert_eq!(eval.expected_label, "预计上传 2.39 GB");
    assert_eq!(eval.hint, SCOPE_HINT_UNKNOWN);
    assert!(eval.show_fix);
    assert_eq!(eval.fix_label, SCOPE_FIX_REFRESH);
    // 分段条按「已用 + 预计上传」占比填充（不冒充剩余/上限）。
    let used_share = 1500.0 / (1500.0 + 2386.0);
    assert!((eval.used_fraction - used_share as f32).abs() < 0.001);
    assert!((eval.used_fraction + eval.estimate_fraction - 1.0).abs() < 0.001);

    // 未知态（云端已用 None）不画填充，但仍允许手动开始与重新获取。
    let unknown = evaluate_scope_estimated(selection, inventory, CloudQuota::Unknown, Some(2386 * MB));
    assert_eq!((unknown.used_fraction, unknown.estimate_fraction), (0.0, 0.0));
    assert_eq!(unknown.used_label, "未获取到配额");
    assert!(unknown.can_start && unknown.show_fix && unknown.fix_label == SCOPE_FIX_REFRESH);
}

#[test]
fn over_quota_without_videos_hides_drop_videos_fix_button() {
    let selection = ScopeSelection::default();
    let inventory = sample_inventory();
    let quota = CloudQuota::Known {
        used_bytes: 1500 * MB,
        total_bytes: 5000 * MB,
    };
    // 仅图像+剪藏就超限（预计上传 4000 MB > 可用 3500 MB）。
    let eval = evaluate_scope_estimated(selection, inventory, quota, Some(4000 * MB));
    assert!(eval.warn && !eval.can_start);
    assert_eq!(eval.over_by, Some(500 * MB));
    assert_eq!(eval.hint, "云端还差 500 MB。请减少同步内容或释放云端空间。");
    assert!(!eval.show_fix && eval.fix_label.is_empty());

    let with_videos = ScopeSelection {
        images: true,
        clips: true,
        videos: true,
    };
    let eval = evaluate_scope_estimated(with_videos, inventory, quota, Some(4500 * MB));
    assert!(eval.show_fix && eval.fix_label == SCOPE_FIX_DROP_VIDEOS);
}

#[test]
fn running_scope_refuses_unchecking_last_selected_category() {
    let mut scope = CloudScopeState::begin_pending();
    scope.selection = ScopeSelection {
        images: false,
        clips: false,
        videos: true,
    };
    assert!(scope.start().is_some());
    assert!(!scope.adjust_started(ScopeCategory::Videos, false), "最后一项不得取消");
    assert!(scope.selection.videos);
    // 有多项时可逐项取消到剩最后一项。
    let mut scope = CloudScopeState::begin_pending();
    assert!(scope.start().is_some());
    assert!(scope.adjust_started(ScopeCategory::Images, false));
    assert!(!scope.adjust_started(ScopeCategory::Clips, false));
    assert!(scope.selection.clips);
}

#[test]
fn pause_button_retries_when_blocked_and_only_toggles_when_really_paused() {
    assert_eq!(scope_pause_action(true, false), ScopePauseAction::RetryNow);
    assert_eq!(scope_pause_action(true, true), ScopePauseAction::TogglePause);
    assert_eq!(scope_pause_action(false, false), ScopePauseAction::TogglePause);
    assert_eq!(scope_pause_action(false, true), ScopePauseAction::TogglePause);
}

#[test]
fn choosing_optimistic_scope_survives_refresh_snapshot_but_explicit_snapshots_win() {
    use fullfold_core::sync::{SyncScope, SyncStartState};
    let mut state = CloudSyncState::new();
    state.reset_for_library(Some("lib_race".to_string()));
    let generation = state.library_gen;
    let conn = CloudConnectionConfig::new_webdav(
        "WebDAV",
        "https://dav.example.com/dav",
        "/Fullfold",
    );
    let base = |scope: SyncScope, start: SyncStartState, last_sync_ms: Option<i64>| CloudSyncSnapshot {
        library_gen: generation,
        library_id: "lib_race".to_string(),
        connection: Some(conn.clone()),
        key_hint: None,
        enabled: true,
        paused: false,
        sync_videos: scope.videos,
        sync_scope: scope,
        sync_start: start,
        last_sync_ms,
        last_sync_summary: None,
        last_error: None,
        recent_log: Vec::new(),
        open_conflicts: Vec::new(),
        syncing: false,
        last_failure: None,
        backoff_until_ms: None,
        backoff_attempts: 0,
        skipped_oversize: Vec::new(),
    };
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot: base(SyncScope::default(), SyncStartState::NotStarted, None),
            outcome: None,
            trigger: CloudSyncTrigger::SaveConnection,
        },
        1_800_000_000_000,
    ));
    // 用户首击勾选视频（本地乐观），入口 Refresh 快照带着旧默认勾选迟到。
    let picked = SyncScope {
        images: true,
        clips: true,
        videos: true,
    };
    state.set_local_scope(picked);
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot: base(SyncScope::default(), SyncStartState::NotStarted, None),
            outcome: None,
            trigger: CloudSyncTrigger::Refresh,
        },
        1_800_000_001_000,
    ));
    assert_eq!(state.sync_scope, picked, "选择页未开始阶段 Refresh 不得吞掉首击勾选");
    assert_eq!(state.scope_view().selection, picked);

    // 稍后设置显式快照以底层为准。
    let clips_only = SyncScope {
        images: false,
        clips: true,
        videos: false,
    };
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot: base(clips_only, SyncStartState::Deferred, None),
            outcome: None,
            trigger: CloudSyncTrigger::SetOptions,
        },
        1_800_000_002_000,
    ));
    assert_eq!(state.sync_scope, clips_only);
    assert!(state.scope_view().deferred());

    // 旧库 Started 快照始终以底层为准。
    assert!(state.apply_update(
        CloudSyncUpdate {
            snapshot: base(SyncScope::default(), SyncStartState::Started, Some(1_800_000_003_000)),
            outcome: None,
            trigger: CloudSyncTrigger::Refresh,
        },
        1_800_000_003_000,
    ));
    assert_eq!(state.sync_scope, SyncScope::default());
    assert!(state.scope_view().started() && state.scope_view().first_sync_completed);
}

#[test]
fn first_sync_completed_only_after_new_connection_success_and_u1_u2_wiring_present() {
    use fullfold_core::sync::{SyncScope, SyncStartState};
    // U2 UI 口径：旧库 Started+旧 last_sync 为已完成；重连保存清 last_sync 后未完成；
    // 明确开始后（首传未成功）仍未完成；首次成功同步回包（last_sync_ms 有值）后才完成。
    let mut cs = CloudSyncState::new();
    cs.connection = Some(CloudConnectionConfig::new_webdav(
        "WebDAV",
        "https://dav.example.com/dav",
        "/Fullfold",
    ));
    cs.sync_scope = SyncScope::default();
    cs.sync_start = SyncStartState::Started;
    cs.last_sync_ms = Some(1_800_000_000_000);
    cs.recompute_status();
    assert!(cs.scope_view().first_sync_completed);
    cs.sync_start = SyncStartState::NotStarted;
    cs.last_sync_ms = None;
    cs.last_sync_summary = None;
    cs.recompute_status();
    assert!(!cs.scope_view().first_sync_completed);
    cs.sync_start = SyncStartState::Started;
    cs.recompute_status();
    assert!(!cs.scope_view().first_sync_completed, "开始后首传成功前仍显示首次同步区块");
    cs.last_sync_ms = Some(1_800_000_010_000);
    cs.recompute_status();
    assert!(cs.scope_view().first_sync_completed);

    // U1：部署完成分支请求容量（否则选择页/运行态容量永久「正在统计…」）。
    let deploy = include_str!("../../src/app/cloud_sync_deploy.rs");
    let ok_start = deploy
        .find("CloudSyncMsg::CloudSyncDeployFinished")
        .expect("部署完成消息分支");
    let ok_body = &deploy[ok_start..];
    let finish = ok_body.find("finish_save()").expect("finish_save");
    let capacity = ok_body.find("cloud_sync_request_capacity").expect("部署完成必须查容量");
    assert!(capacity > finish, "部署完成 finish_save 后应请求容量");
    assert!(ok_body.contains("cloud_sync_refresh(cx)"));
    // U2：重连/断开持久化清理旧存储最近同步时间与摘要（保留 log/history/基线/墓碑）。
    let persist = include_str!("../../src/bg/cloud_sync_persist.rs");
    let bg = include_str!("../../src/bg/cloud_sync.rs");
    for source in [persist, bg] {
        assert!(source.contains("state.last_sync_ms = None;"));
        assert!(source.contains("state.last_sync_summary = None;"));
    }
    assert!(!persist.contains("state.log.clear()"));
    assert!(!bg.contains("state.log.clear()"));
}

#[test]
fn blocked_first_sync_without_progress_uses_blocked_copy_and_primary_continue() {
    let selection = ScopeSelection::default();
    let inventory = Some(sample_inventory());
    // 真实 507 后 apply_update 清 progress=None：仍必须显示阻塞文案与主按钮「继续同步」。
    let view = scope_run_view(selection, inventory, None, false, false, true, "WebDAV", 0);
    assert_eq!(view.phase, SCOPE_BLOCKED_PHASE);
    assert_eq!(view.status, SCOPE_BLOCKED_NOTE);
    assert!(view.blocked && !view.done);
    assert_eq!(view.pause_label, Some("继续同步"));
    assert!(view.pause_primary);
    assert_eq!(view.percent, 0);
    assert_eq!(view.scanned_label, "0 / 1,596 项");
    assert_eq!(view.uploaded_label, "0 / 1,596 项");
    assert!(view.bytes_label.starts_with("已上传 0 MB / 2.39 GB"));
    // 同一状态下点击「继续同步」→ RetryNow（手动重试、不改 paused）。
    assert_eq!(scope_pause_action(view.blocked, false), ScopePauseAction::RetryNow);
    // 非阻塞且无进度保持原「等待开始 / 暂停同步」。
    let waiting = scope_run_view(selection, inventory, None, false, false, false, "WebDAV", 0);
    assert_eq!(waiting.phase, "等待开始");
    assert!(!waiting.blocked && waiting.pause_label == Some("暂停同步"));
    // 真暂停且无进度保持「已暂停 / 继续同步」（toggle）。
    let paused = scope_run_view(selection, inventory, None, true, false, false, "WebDAV", 0);
    assert_eq!(paused.phase, "已暂停");
    assert_eq!(paused.pause_label, Some("继续同步"));
    assert_eq!(scope_pause_action(paused.blocked, true), ScopePauseAction::TogglePause);
}

#[test]
fn top_status_row_blocked_toggle_label_and_retry_action_match_scope_block() {
    // 顶部状态行在 QuotaFull 且未暂停时：文案「继续同步」，点击走 RetryNow（不是暂停）。
    assert_eq!(daily_pause_toggle_label(true, false), "继续同步");
    assert_eq!(scope_pause_action(true, false), ScopePauseAction::RetryNow);
    // 真暂停仍显示继续并切换暂停；正常运行显示暂停并切换暂停。
    assert_eq!(daily_pause_toggle_label(false, true), "继续同步");
    assert_eq!(scope_pause_action(false, true), ScopePauseAction::TogglePause);
    assert_eq!(daily_pause_toggle_label(false, false), "暂停同步");
    assert_eq!(scope_pause_action(false, false), ScopePauseAction::TogglePause);
    // 接线断言：运行态顶部按钮使用该文案并以 scope_pause_resume 分发。
    let running = include_str!("../../src/ui/settings/cloud_sync/running.rs");
    assert!(running.contains("daily_pause_toggle_label(true, paused)"));
    assert!(running.contains("cloud_sync_scope_pause_resume(cx)"));
    assert!(!running.contains("cloud_sync_toggle_pause(cx)"));
}

#[test]
fn prototype_1000_based_capacity_formatting() {
    // 原型 JS：x>=1000 ? +(x/1000).toFixed(2)+" GB" : Math.round(x)+" MB"
    assert_eq!(format_scope_size(2300 * MB), "2.3 GB");
    assert_eq!(format_scope_size(1800 * MB), "1.8 GB");
    assert_eq!(format_scope_size(2386 * MB), "2.39 GB");
    assert_eq!(format_scope_size(686 * MB), "686 MB");
    assert_eq!(format_scope_size(1114 * MB), "1.11 GB");
    // 定稿原型数据：图像 2300 + 剪藏 86 + 视频 1800；可用 3500 MB（已用 1500 / 上限 5000）。
    let inventory = sample_inventory();
    let base = evaluate_scope(ScopeSelection::default(), inventory, sample_quota());
    assert_eq!(base.expected_label, "预计上传 2.39 GB");
    assert_eq!(base.hint, "同步后预计还剩 1.11 GB。");
    let all = evaluate_scope(
        ScopeSelection {
            images: true,
            clips: true,
            videos: true,
        },
        inventory,
        sample_quota(),
    );
    assert_eq!(all.hint, "云端还差 686 MB。请减少同步内容或释放云端空间。");
    assert_eq!(all.fix_label, "取消选择视频");
}
