//! devtools 云同步场景探针：按 `FULLFOLD_DEVTOOLS` 规格在隔离库上铺设
//! 设置 › 云同步各场景、阅读器冲突卡/撤销条与版本历史弹窗，供真窗验收截图与硬断言。
//!
//! 仅 `devtools` feature 编入；只改内存界面状态，不发起真实网络/磁盘同步，
//! 状态文件绝不输出令牌、密钥、连接密钥或配对码明文。

use std::collections::HashMap;

use gpui_kit::{Context, Window};
use serde_json::Value;

use fullfold_core::sync::merge::word_diff;
use fullfold_core::sync::{
    BlockConflict, ConflictChoice, ConflictDetail, ConflictRecordDraft, ConflictResolution,
    SyncLogEntry, SyncPhase, SyncProgress, VersionEntry, VersionPreview,
};

use super::cloud_scene_scope::{backend_config, form_samples};
use super::{truthy, value};
use crate::state::cloud_sync::*;
use crate::ui::settings_modal::SettingsTab;
use crate::AppView;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SceneKind {
    Start,
    S3Form,
    WebDavForm,
    DeployWizard,
    SelfHostedKeyForm,
    SelfHostedPairForm,
    Running,
    Devices,
    DeployProgress,
    DeployPaused,
    DeployFailed,
    Conflict,
    Receipt,
    History,
    ScopeChoose,
    ScopeWarn,
    ScopeUnknown,
    ScopeDeferred,
    FirstSync,
    FirstSyncPaused,
    FirstSyncBlocked,
}

fn parse_scene(raw: &str) -> Option<SceneKind> {
    Some(match raw.trim().to_ascii_lowercase().as_str() {
        "start" => SceneKind::Start,
        "s3_form" | "s3" => SceneKind::S3Form,
        "webdav_form" | "webdav" | "dav" => SceneKind::WebDavForm,
        "deploy_wizard" | "deploy" => SceneKind::DeployWizard,
        "selfhost_key_form" | "selfhost_key" | "key_form" => SceneKind::SelfHostedKeyForm,
        "selfhost_pair_form" | "selfhost_pair" | "pair_form" => SceneKind::SelfHostedPairForm,
        "running" => SceneKind::Running,
        "devices" => SceneKind::Devices,
        "deploy_progress" => SceneKind::DeployProgress,
        "deploy_paused" => SceneKind::DeployPaused,
        "deploy_failed" => SceneKind::DeployFailed,
        "conflict" => SceneKind::Conflict,
        "receipt" => SceneKind::Receipt,
        "history" => SceneKind::History,
        "scope_choose" | "scope" | "first_choose" => SceneKind::ScopeChoose,
        "scope_warn" | "scope_over" | "first_warn" => SceneKind::ScopeWarn,
        "scope_unknown" | "first_unknown" => SceneKind::ScopeUnknown,
        "scope_deferred" | "deferred" => SceneKind::ScopeDeferred,
        "first_sync" | "scope_running" | "scope_progress" => SceneKind::FirstSync,
        "first_sync_paused" | "scope_paused" => SceneKind::FirstSyncPaused,
        "first_sync_blocked" | "scope_blocked" => SceneKind::FirstSyncBlocked,
        _ => return None,
    })
}

struct StatusSeed {
    enabled: bool,
    paused: bool,
    syncing: bool,
    failure: Option<CloudFailure>,
    backoff_until: Option<i64>,
    attempts: u32,
    open_conflicts: Vec<ConflictRecordDraft>,
}

fn placeholder_conflict(now: i64) -> ConflictRecordDraft {
    ConflictRecordDraft {
        id: "cf_01example0000000000000099".to_string(),
        item_id: "item_demo_conflict".to_string(),
        path: "items/item_demo_conflict/files/content.md".to_string(),
        created_ms: now - 7_200_000,
        base_text: "示例文本".to_string(),
        ours_text: "本机修改后的示例文本".to_string(),
        theirs_text: "Theirs example text".to_string(),
        blocks: Vec::new(),
        ours_updated_at_ms: now - 600_000,
        theirs_updated_at_ms: now - 7_200_000,
    }
}

fn status_seed(key: &str, now: i64) -> StatusSeed {
    let mut seed = StatusSeed {
        enabled: true,
        paused: false,
        syncing: false,
        failure: None,
        backoff_until: None,
        attempts: 0,
        open_conflicts: Vec::new(),
    };
    match key.trim().to_ascii_lowercase().as_str() {
        "syncing" => seed.syncing = true,
        "offline" => {
            seed.failure = Some(CloudFailure {
                kind: CloudFailureKind::Transient,
                message: "网络不可用，改动已保存在本机，联网后自动同步。".to_string(),
                retryable: true,
            });
            seed.backoff_until = Some(now + 30_000);
            seed.attempts = 1;
        }
        "quota" => {
            seed.failure = Some(CloudFailure {
                kind: CloudFailureKind::Quota,
                message: "云端空间已满，请清理空间后再试。".to_string(),
                retryable: false,
            });
        }
        "conflict" => seed.open_conflicts.push(placeholder_conflict(now)),
        "auth_expired" => seed.failure = Some(CloudFailure::auth("密钥失效，请重新连接")),
        "error" => seed.failure = Some(CloudFailure::other("同步失败，请稍后重试。")),
        "paused" => seed.paused = true,
        "disabled" => seed.enabled = false,
        _ => {}
    }
    seed
}

fn apply_start(app: &mut AppView) {
    let cs = &mut app.cloud_sync;
    cs.connection = None;
    cs.library_id = None;
    cs.enabled = true;
    cs.paused = false;
    cs.syncing = false;
    cs.testing = false;
    cs.last_failure = None;
    cs.backoff_until = None;
    cs.backoff_attempts = 0;
    cs.pending_local_change = false;
    cs.open_conflicts.clear();
    cs.conflict_detail = None;
    cs.conflict_detail_for = None;
    cs.conflict_detail_loading = false;
    cs.conflict_resolving = None;
    cs.conflict_resolving_item = None;
    cs.last_conflict_resolution = None;
    cs.conflict_undo_item = None;
    cs.history_open = false;
    cs.pairing_code = None;
    cs.key_hint = None;
    cs.revealed_connection_key = None;
    cs.recompute_status();
    let ui = &mut app.window_controls.cloud_sync_ui;
    ui.reset_for_entry(false);
    app.window_controls.cloud_sync_inputs = None;
    app.cloud_sync.selfhost_error = None;
    app.cloud_sync.test_feedback = None;
}

fn apply_form(app: &mut AppView, spec: &str, scene: CloudSyncScene) {
    let connected = app.cloud_sync.connected();
    let ui = &mut app.window_controls.cloud_sync_ui;
    ui.reset_for_entry(connected);
    ui.navigate(scene);
    if let Some(draft) = ui.ensure_draft(scene) {
        for (index, sample) in form_samples(scene).iter().enumerate() {
            draft.set_field(index, sample);
        }
    }
    app.window_controls.cloud_sync_inputs = None;
    app.cloud_sync.selfhost_error = None;
    app.cloud_sync.test_feedback = None;
    let test_ok = value(spec, "cloud_test_ok").as_deref().is_some_and(truthy);
    if test_ok
        && matches!(
            scene,
            CloudSyncScene::S3Form | CloudSyncScene::WebDavForm | CloudSyncScene::SelfHostedKeyForm
        )
        && let Some(draft) = app.window_controls.cloud_sync_ui.draft_mut(scene)
        && draft.begin_test()
    {
        draft.apply_test_result(&Ok(TEST_OK_TEXT.to_string()));
    }
}

fn apply_running(app: &mut AppView, spec: &str) {
    let now = cloud_now_ms();
    let backend = value(spec, "cloud_backend").unwrap_or_else(|| "s3".to_string());
    let videos = value(spec, "cloud_videos").as_deref().is_some_and(truthy);
    let status_key = value(spec, "cloud_status").unwrap_or_else(|| "synced".to_string());
    let seed = status_seed(&status_key, now);
    let cs = &mut app.cloud_sync;
    cs.connection = Some(backend_config(&backend));
    cs.library_id = Some("lib_demo".to_string());
    cs.enabled = seed.enabled;
    cs.paused = seed.paused;
    cs.syncing = seed.syncing;
    cs.testing = false;
    cs.sync_videos = videos;
    cs.sync_scope = fullfold_core::sync::SyncScope {
        videos,
        ..fullfold_core::sync::SyncScope::default()
    };
    cs.sync_start = fullfold_core::sync::SyncStartState::Started;
    cs.capacity = Some(super::cloud_scene_scope::sample_capacity(
        cs.sync_scope,
        super::cloud_scene_scope::known_quota_sample(),
    ));
    cs.capacity_loading = false;
    cs.last_failure = seed.failure;
    cs.backoff_until = seed.backoff_until;
    cs.backoff_attempts = seed.attempts;
    cs.pending_local_change = false;
    cs.open_conflicts = seed.open_conflicts;
    cs.last_sync_ms = Some(now - 60_000);
    cs.last_sync_summary = Some("同步了 2 条批注".to_string());
    cs.recent_log = vec![
        SyncLogEntry {
            at_ms: now - 11 * 60 * 1000,
            summary: "更新了 6 张封面".to_string(),
            uploaded_files: 6,
            ..SyncLogEntry::default()
        },
        SyncLogEntry {
            at_ms: now - 5 * 60 * 1000,
            summary: "收到 3 篇剪藏".to_string(),
            downloaded_items: 3,
            ..SyncLogEntry::default()
        },
        SyncLogEntry {
            at_ms: now - 60 * 1000,
            summary: "同步了 2 条批注".to_string(),
            uploaded_items: 2,
            ..SyncLogEntry::default()
        },
    ];
    cs.conflict_detail = None;
    cs.conflict_detail_for = None;
    cs.conflict_detail_loading = false;
    cs.conflict_resolving = None;
    cs.conflict_resolving_item = None;
    cs.conflict_undo_item = None;
    cs.last_conflict_resolution = None;
    cs.last_conflict_error = None;
    cs.conflict_exit_detail = None;
    cs.conflict_diff_expanded = false;
    cs.conflict_diff_anim.jump(0.0);
    cs.conflict_diff_anim_running = false;
    cs.history_open = false;
    cs.history_loading = false;
    cs.history_error = None;
    cs.history_restoring = false;
    cs.key_hint = None;
    cs.pairing_code = None;
    cs.revealed_connection_key = None;
    cs.recompute_status();
    let ui = &mut app.window_controls.cloud_sync_ui;
    ui.reset_for_entry(true);
    if value(spec, "cloud_confirm").as_deref().is_some_and(truthy) {
        ui.open_disconnect_confirm();
    }
    app.window_controls.cloud_sync_inputs = None;
    app.cloud_sync.selfhost_error = None;
    app.cloud_sync.test_feedback = None;
}

fn apply_devices(app: &mut AppView, spec: &str) {
    apply_running(app, spec);
    let now = cloud_now_ms();
    app.cloud_sync.key_hint = Some("qk_••••1a2b".to_string());
    app.cloud_sync.pairing_code = Some(PairingCodeView {
        code: "qp_example".to_string(),
        expires_at_ms: now + 598_000,
    });
    let ui = &mut app.window_controls.cloud_sync_ui;
    ui.confirm_disconnect = false;
    ui.confirm_focused = false;
    ui.navigate(CloudSyncScene::DevicesPairing);
}

fn apply_deploy(app: &mut AppView, spec: &str, kind: SceneKind) {
    apply_form(app, spec, CloudSyncScene::DeployWizard);
    let deploy = &mut app.window_controls.cloud_sync_ui.deploy;
    deploy.elapsed_secs = 9.0;
    deploy.status = DeployStatus::Running;
    deploy.real_step = Some(1);
    deploy.has_checkpoint = true;
    deploy.has_pending_save = false;
    deploy.detail = Some("正在创建数据库…".to_string());
    match kind {
        SceneKind::DeployPaused => deploy.pause(),
        SceneKind::DeployFailed => deploy.fail("部署中断，请检查网络后重试。"),
        _ => {}
    }
}

struct CurrentArticle {
    id: String,
    rel_dir: String,
    title: Option<String>,
}

fn relative_item_dir(app: &AppView, dir: Option<&std::path::Path>, id: &str) -> String {
    if let (Some(root), Some(dir)) = (app.lib.as_ref().map(|lib| &lib.root), dir)
        && let Ok(rel) = dir.strip_prefix(root)
    {
        let text = rel.to_string_lossy().replace('\\', "/");
        let trimmed = text.trim_matches('/');
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    format!("items/{id}")
}

pub(super) fn current_item_id(app: &AppView) -> Option<String> {
    app.clip_reader
        .as_ref()
        .map(|clip| clip.id.clone())
        .or_else(|| app.collection.selection.first().cloned())
        .or_else(|| app.collection.items.first().map(|item| item.id.clone()))
}

fn current_article(app: &AppView) -> Option<CurrentArticle> {
    if let Some(clip) = &app.clip_reader {
        let title = clip
            .item
            .as_ref()
            .map(|item| item.title.clone())
            .or_else(|| {
                app.collection
                    .items
                    .iter()
                    .find(|item| item.id == clip.id)
                    .map(|item| item.title.clone())
            })
            .filter(|title| !title.trim().is_empty());
        return Some(CurrentArticle {
            id: clip.id.clone(),
            rel_dir: relative_item_dir(app, clip.dir.as_deref(), &clip.id),
            title,
        });
    }
    let id = current_item_id(app)?;
    let title = app
        .collection
        .items
        .iter()
        .find(|item| item.id == id)
        .map(|item| item.title.clone())
        .filter(|title| !title.trim().is_empty());
    Some(CurrentArticle {
        rel_dir: relative_item_dir(app, None, &id),
        id,
        title,
    })
}

const BASE_BLOCK_1: &str = "同步说明：Fullfold 会把本地改动备份到云端，下次联网时再合并。";
const OURS_BLOCK_1: &str = "同步说明：Fullfold 会把本地改动安全备份到云端，下次联网时自动合并。";
const THEIRS_BLOCK_1: &str = "同步说明：Fullfold Sync 会把本地修改上传到云端，下次联网时再合并。";
const BASE_BLOCK_2: &str = "Conflict note: 两台设备修改了同一段文字，需要选择保留哪一份。";
const OURS_BLOCK_2: &str = "Conflict note: 两台设备同时修改了同一段文字，请确认保留本机版本。";
const THEIRS_BLOCK_2: &str =
    "Conflict note: Two devices edited the same paragraph, please choose which one to keep.";

fn demo_conflict(
    item_id: &str,
    rel_dir: &str,
    now: i64,
) -> (ConflictRecordDraft, String, String) {
    let base_text = format!("{BASE_BLOCK_1}\n\n{BASE_BLOCK_2}");
    let ours_text = format!("{OURS_BLOCK_1}\n\n{OURS_BLOCK_2}");
    let theirs_text = format!("{THEIRS_BLOCK_1}\n\n{THEIRS_BLOCK_2}");
    let record = ConflictRecordDraft {
        id: "cf_01example0000000000000001".to_string(),
        item_id: item_id.to_string(),
        path: format!("{rel_dir}/files/content.md"),
        created_ms: now - 7_200_000,
        base_text,
        ours_text: ours_text.clone(),
        theirs_text: theirs_text.clone(),
        blocks: vec![
            BlockConflict {
                base: BASE_BLOCK_1.to_string(),
                ours: OURS_BLOCK_1.to_string(),
                theirs: THEIRS_BLOCK_1.to_string(),
            },
            BlockConflict {
                base: BASE_BLOCK_2.to_string(),
                ours: OURS_BLOCK_2.to_string(),
                theirs: THEIRS_BLOCK_2.to_string(),
            },
        ],
        ours_updated_at_ms: now - 600_000,
        theirs_updated_at_ms: now - 7_200_000,
    };
    (record, ours_text, theirs_text)
}

fn apply_conflict(app: &mut AppView, spec: &str) {
    let now = cloud_now_ms();
    let Some(target) = current_article(app) else {
        return;
    };
    let (record, ours_text, theirs_text) = demo_conflict(&target.id, &target.rel_dir, now);
    let detail = ConflictDetail {
        word_diff: word_diff(&ours_text, &theirs_text),
        record: record.clone(),
        open: true,
    };
    let id = record.id.clone();
    let expanded = value(spec, "cloud_diff").as_deref().is_some_and(truthy);
    let cs = &mut app.cloud_sync;
    cs.open_conflicts = vec![record];
    cs.conflict_detail = Some(detail);
    cs.conflict_detail_for = Some(id);
    cs.conflict_detail_loading = false;
    cs.last_conflict_error = None;
    cs.conflict_resolving = None;
    cs.conflict_resolving_item = None;
    cs.conflict_exit_detail = None;
    cs.conflict_diff_expanded = expanded;
    cs.conflict_diff_anim.jump(if expanded { 1.0 } else { 0.0 });
    cs.conflict_diff_anim_running = false;
    cs.last_conflict_resolution = None;
    cs.conflict_undo_item = None;
    cs.conflict_undoing = false;
    cs.history_open = false;
    app.window_controls.cloud_sync_ui.history_open = false;
}

fn apply_receipt(app: &mut AppView, cx: &mut Context<AppView>) {
    let now = cloud_now_ms();
    let Some(item_id) = current_item_id(app) else {
        return;
    };
    let cs = &mut app.cloud_sync;
    cs.open_conflicts.clear();
    cs.conflict_detail = None;
    cs.conflict_detail_for = None;
    cs.conflict_detail_loading = false;
    cs.conflict_resolving = None;
    cs.conflict_resolving_item = None;
    cs.conflict_exit_detail = None;
    cs.conflict_diff_expanded = false;
    cs.conflict_diff_anim.jump(0.0);
    cs.conflict_diff_anim_running = false;
    cs.last_conflict_error = None;
    cs.last_conflict_resolution = Some(ConflictResolution {
        conflict_id: "cf_01example0000000000000001".to_string(),
        choice: ConflictChoice::KeepLocal,
        undo_token: "undo_example".to_string(),
        undo_expires_ms: now + 10_000,
        duplicate_path: None,
    });
    cs.conflict_undo_item = Some(item_id);
    cs.conflict_undoing = false;
    cs.history_open = false;
    app.window_controls.cloud_sync_ui.history_open = false;
    app.start_conflict_undo_countdown(cx);
}

const HISTORY_COMMITS: [&str; 3] = [
    "9f3c1a7b2d4e6f80a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718",
    "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809",
    "7c8d9e0f1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d",
];
const HISTORY_TREES: [&str; 3] = [
    "b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90a1",
    "c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2",
    "d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3",
];

fn history_body(index: usize) -> &'static str {
    match index {
        0 => "这是当前版本的正文，保留了最新的修改与批注。",
        1 => "这是上一版正文：记录了两条新增的剪藏与一条批注。",
        _ => "这是更早一版正文：最初的文章草稿，还没有批注。",
    }
}

fn apply_history(app: &mut AppView, cx: &mut Context<AppView>) {
    let now = cloud_now_ms();
    let Some(target) = current_article(app) else {
        return;
    };
    let title = target
        .title
        .clone()
        .unwrap_or_else(|| "示例文章".to_string());
    let entries = vec![
        VersionEntry {
            commit: HISTORY_COMMITS[0].to_string(),
            tree: HISTORY_TREES[0].to_string(),
            time_ms: now,
            device: "this-device".to_string(),
            device_name: "这台设备".to_string(),
            message: "编辑文章".to_string(),
            summary: "编辑文章".to_string(),
            current: true,
        },
        VersionEntry {
            commit: HISTORY_COMMITS[1].to_string(),
            tree: HISTORY_TREES[1].to_string(),
            time_ms: now - 3_600_000,
            device: "alice-laptop".to_string(),
            device_name: "Alice 的 MacBook".to_string(),
            message: "上传 2 项".to_string(),
            summary: "上传 2 项".to_string(),
            current: false,
        },
        VersionEntry {
            commit: HISTORY_COMMITS[2].to_string(),
            tree: HISTORY_TREES[2].to_string(),
            time_ms: now - 7_200_000,
            device: "alice-laptop".to_string(),
            device_name: "Alice 的 MacBook".to_string(),
            message: "编辑文章".to_string(),
            summary: "编辑文章".to_string(),
            current: false,
        },
    ];
    let mut previews = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        previews.insert(
            entry.commit.clone(),
            VersionPreviewState::Ready(VersionPreview {
                content_md: format!("# {title}\n\n{}", history_body(index)),
                title: Some(title.clone()),
            }),
        );
    }
    let selected = entries[0].commit.clone();
    let cs = &mut app.cloud_sync;
    cs.history = entries;
    cs.history_loading = false;
    cs.history_error = None;
    cs.history_restoring = false;
    cs.history_action_error = None;
    cs.history_action_message = None;
    cs.history_selected = Some(selected);
    cs.history_previews = previews;
    cs.history_article_dir = Some(target.id.clone());
    cs.history_article_title = Some(title);
    cs.history_article_id = Some(target.id);
    cs.history_return_reader = true;
    cs.history_focus_pending = false;
    cs.history_focus = CloudHistoryFocus::Close;
    cs.history_select_current_pending = false;
    cs.history_open = true;
    app.window_controls.cloud_sync_ui.history_open = true;
    cx.notify();
}

/// `apply_after_list` 中在 `open=` / `settings=` 之后调用；仅 spec 含 `cloud_scene=` 时生效。
pub(super) fn apply(
    app: &mut AppView,
    window: &mut Window,
    spec: &str,
    cx: &mut Context<AppView>,
) {
    let Some(raw) = value(spec, "cloud_scene") else {
        return;
    };
    let Some(kind) = parse_scene(&raw) else {
        return;
    };
    let reader_scene = matches!(
        kind,
        SceneKind::Conflict | SceneKind::Receipt | SceneKind::History
    );
    if reader_scene {
        if app.window_controls.settings_tab.is_some() {
            app.close_settings(window, cx);
        }
    } else if app.window_controls.settings_tab != Some(SettingsTab::CloudSync) {
        app.open_settings(SettingsTab::CloudSync, cx);
    }
    match kind {
        SceneKind::Start => apply_start(app),
        SceneKind::S3Form => apply_form(app, spec, CloudSyncScene::S3Form),
        SceneKind::WebDavForm => apply_form(app, spec, CloudSyncScene::WebDavForm),
        SceneKind::DeployWizard => apply_form(app, spec, CloudSyncScene::DeployWizard),
        SceneKind::SelfHostedKeyForm => apply_form(app, spec, CloudSyncScene::SelfHostedKeyForm),
        SceneKind::SelfHostedPairForm => {
            apply_form(app, spec, CloudSyncScene::SelfHostedPairForm)
        }
        SceneKind::Running => apply_running(app, spec),
        SceneKind::Devices => apply_devices(app, spec),
        SceneKind::DeployProgress | SceneKind::DeployPaused | SceneKind::DeployFailed => {
            apply_deploy(app, spec, kind)
        }
        SceneKind::Conflict => apply_conflict(app, spec),
        SceneKind::Receipt => apply_receipt(app, cx),
        SceneKind::History => apply_history(app, cx),
        SceneKind::ScopeChoose
        | SceneKind::ScopeWarn
        | SceneKind::ScopeUnknown
        | SceneKind::ScopeDeferred
        | SceneKind::FirstSync
        | SceneKind::FirstSyncPaused
        | SceneKind::FirstSyncBlocked => super::cloud_scene_scope::apply_scope(app, spec, kind),
    }
    // 隔离打开设置时已派发的旧代次刷新/检查点回包，避免迟到覆盖本次验收状态。
    app.cloud_sync.library_gen = app.cloud_sync.library_gen.wrapping_add(1).max(1);
    cx.notify();
}


fn status_name(status: &CloudSyncStatus) -> &'static str {
    match status {
        CloudSyncStatus::Disabled => "Disabled",
        CloudSyncStatus::Paused => "Paused",
        CloudSyncStatus::Synced => "Synced",
        CloudSyncStatus::Syncing => "Syncing",
        CloudSyncStatus::OfflineStaged => "OfflineStaged",
        CloudSyncStatus::QuotaFull => "QuotaFull",
        CloudSyncStatus::Conflict => "Conflict",
        CloudSyncStatus::AuthExpired => "AuthExpired",
        CloudSyncStatus::Error(_) => "Error",
        CloudSyncStatus::PartialUpload => "PartialUpload",
    }
}

fn backend_kind_name(kind: CloudBackendKind) -> &'static str {
    match kind {
        CloudBackendKind::S3 => "s3",
        CloudBackendKind::WebDav => "webdav",
        CloudBackendKind::SelfHosted => "selfhost",
    }
}

fn endpoint_host(raw: &str) -> Option<String> {
    let after = raw.trim().split_once("://")?.1;
    let authority = after.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority
        .rsplit_once('@')
        .map(|(_, host)| host)
        .unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host).trim();
    (!host.is_empty()).then(|| host.to_string())
}

fn backend_host(connection: &CloudConnectionConfig) -> Option<String> {
    match connection {
        CloudConnectionConfig::S3 { endpoint, .. } => endpoint_host(endpoint),
        CloudConnectionConfig::WebDav { url, .. } => endpoint_host(url),
        CloudConnectionConfig::SelfHosted { endpoint, .. } => endpoint_host(endpoint),
    }
}

fn deploy_status_name(deploy: &DeployProgress) -> &'static str {
    match deploy.status {
        DeployStatus::Idle => "idle",
        DeployStatus::Running => "running",
        DeployStatus::Paused => "paused",
        DeployStatus::Failed(_) => "failed",
    }
}

fn scene_name(
    cs: &CloudSyncState,
    ui: &CloudSyncUiState,
    settings_open: bool,
    current_item: Option<&str>,
    now: i64,
) -> &'static str {
    if cs.history_open {
        return "history";
    }
    if settings_open {
        return match ui.scene {
            CloudSyncScene::Start => "start",
            CloudSyncScene::S3Form => "s3_form",
            CloudSyncScene::WebDavForm => "webdav_form",
            CloudSyncScene::DeployWizard => "deploy_wizard",
            CloudSyncScene::SelfHostedKeyForm => "selfhost_key_form",
            CloudSyncScene::SelfHostedPairForm => "selfhost_pair_form",
            CloudSyncScene::DevicesPairing => "devices",
            CloudSyncScene::Running => "running",
            CloudSyncScene::ScopeChoose => "scope_choose",
            CloudSyncScene::ScopeDeferred => "scope_deferred",
        };
    }
    if ui.scene == CloudSyncScene::DevicesPairing {
        return "devices";
    }
    let undo_visible = cs
        .last_conflict_resolution
        .as_ref()
        .is_some_and(|resolution| resolution.undo_expires_ms > now);
    if undo_visible
        && current_item.is_some()
        && cs.conflict_undo_item.as_deref() == current_item
    {
        return "receipt";
    }
    if current_item.is_some_and(|id| conflict_for_item(&cs.open_conflicts, id).is_some()) {
        return "conflict";
    }
    "start"
}

pub(super) fn cloud_state_json(
    cs: &CloudSyncState,
    ui: &CloudSyncUiState,
    settings_open: bool,
    current_item: Option<&str>,
    now: i64,
) -> Value {
    let resolution = cs.last_conflict_resolution.as_ref();
    let undo_visible = resolution.is_some_and(|item| item.undo_expires_ms > now);
    let undo_remaining_ms = resolution.map(|item| (item.undo_expires_ms - now).max(0));
    let backend_kind = cs.connection.as_ref().map(|conn| backend_kind_name(conn.kind()));
    let host = cs.connection.as_ref().and_then(backend_host);
    serde_json::json!({
        "scene": scene_name(cs, ui, settings_open, current_item, now),
        "connected": cs.connected(),
        "backend_kind": backend_kind,
        "backend_host": host,
        "status": status_name(&cs.status),
        "enabled": cs.enabled,
        "paused": cs.paused,
        "sync_videos": cs.sync_videos,
        "busy": cs.busy,
        "open_conflicts": cs.open_conflicts.len(),
        "conflict_detail_present": cs.conflict_detail.is_some(),
        "conflict_diff_expanded": cs.conflict_diff_expanded,
        "conflict_resolving": cs.conflict_resolving.is_some(),
        "undo_visible": undo_visible,
        "undo_remaining_ms": undo_remaining_ms,
        "history_open": cs.history_open,
        "history_len": cs.history.len(),
        "history_selected": cs.history_selected.clone(),
        "history_loading": cs.history_loading,
        "history_restoring": cs.history_restoring,
        "deploy_status": deploy_status_name(&ui.deploy),
        "deploy_elapsed_secs": ui.deploy.elapsed_secs,
        "deploy_real_step": ui.deploy.real_step,
        "deploy_has_checkpoint": ui.deploy.has_checkpoint,
        "deploy_has_pending_save": ui.deploy.has_pending_save,
        "pairing_code_present": cs.pairing_code.is_some(),
        "key_hint": cs.key_hint.clone(),
        "confirm_disconnect": ui.confirm_disconnect,
        "scope_phase": match cs.scope_view().phase {
            ScopeFlowPhase::Started => "started",
            ScopeFlowPhase::Choosing => "choosing",
            ScopeFlowPhase::Deferred => "deferred",
        },
        "scope_selection": {
            "images": cs.sync_scope.images,
            "clips": cs.sync_scope.clips,
            "videos": cs.sync_scope.videos,
        },
        "scope_quota_known": cs.scope_view().quota.is_known(),
        "scope_over": cs.scope_view().evaluation().warn,
        "scope_can_start": cs.scope_view().evaluation().can_start,
        "scope_hint": cs.scope_view().evaluation().hint,
        "scope_expected": cs.scope_view().evaluation().expected_label,
        "scope_first_completed": cs.scope_view().first_sync_completed,
        "progress_percent": cs.progress.as_ref().and_then(|progress| {
            progress.bytes_upload_total.filter(|total| *total > 0).map(|total| {
                ((progress.bytes_uploaded.min(total) as f64 / total as f64) * 100.0).floor() as u32
            })
        }),
    })
}

pub(super) fn state_json(app: &AppView) -> Value {
    let settings_open = app.window_controls.settings_tab == Some(SettingsTab::CloudSync);
    let current = current_item_id(app);
    cloud_state_json(
        &app.cloud_sync,
        &app.window_controls.cloud_sync_ui,
        settings_open,
        current.as_deref(),
        cloud_now_ms(),
    )
}

#[cfg(test)]
#[path = "../../tests/unit/cloud_scene_tests.rs"]
mod tests;
