//! devtools 云同步「首次选择范围 / 稍后设置 / 首次同步进度」隔离合成场景。

use super::cloud_scene::SceneKind;
use super::{truthy, value};
use crate::state::cloud_sync::*;
use crate::AppView;
use fullfold_core::sync::{CategoryUsage, ScopeUsage, SyncCapacity, SyncPhase, SyncProgress, SyncScope, SyncStartState};

pub(super) fn form_samples(scene: CloudSyncScene) -> &'static [&'static str] {
    match scene {
        CloudSyncScene::S3Form => &[
            "https://s3.example.com",
            "alice-clips",
            "auto",
            "fullfold",
            "alice-access-id",
            "example-secret",
        ],
        CloudSyncScene::WebDavForm => &[
            "https://dav.example.com/dav",
            "/Fullfold",
            "alice@example.com",
            "example-secret",
        ],
        CloudSyncScene::DeployWizard => &["example-secret"],
        CloudSyncScene::SelfHostedKeyForm => &["https://sync.example.com", "example-secret"],
        CloudSyncScene::SelfHostedPairForm => &["https://sync.example.com", "qp_example"],
        _ => &[],
    }
}

pub(super) fn backend_config(raw: &str) -> CloudConnectionConfig {
    match raw.trim().to_ascii_lowercase().as_str() {
        "webdav" | "web_dav" | "dav" => CloudConnectionConfig::new_webdav(
            "WebDAV",
            "https://dav.example.com/dav",
            "/Fullfold",
        ),
        "selfhost" | "self_hosted" | "self-hosted" => {
            CloudConnectionConfig::new_self_hosted("自部署", "https://sync.example.com")
        }
        _ => CloudConnectionConfig::new_s3(
            "S3",
            "https://s3.example.com",
            "alice-clips",
            "auto",
            "fullfold",
        ),
    }
}

/// 定稿原型的隔离合成样本：图像 1,284 张 · 2.3 GB、剪藏 312 篇 · 86 MB、视频 12 个 · 1.8 GB。
pub(super) fn sample_usage() -> ScopeUsage {
    const MB: u64 = 1024 * 1024;
    ScopeUsage {
        images: CategoryUsage {
            count: 1284,
            bytes: 2300 * MB,
        },
        clips: CategoryUsage {
            count: 312,
            bytes: 86 * MB,
        },
        videos: CategoryUsage {
            count: 12,
            bytes: 1800 * MB,
        },
    }
}

pub(super) fn sample_capacity(scope: SyncScope, quota: CloudQuota) -> SyncCapacity {
    const MB: u64 = 1024 * 1024;
    let usage = sample_usage();
    let (cloud_used_bytes, cloud_limit_bytes) = match quota {
        CloudQuota::Unknown => (None, None),
        CloudQuota::UsedOnly { used_bytes } => (Some(used_bytes), None),
        CloudQuota::Known {
            used_bytes,
            total_bytes,
        } => (Some(used_bytes), Some(total_bytes)),
    };
    // 合成样本：预计上传 = 所选分类本地快照总字节。
    let estimated_upload_bytes = usage.selected_bytes(&scope);
    SyncCapacity {
        scope,
        usage,
        selected_bytes: estimated_upload_bytes,
        estimated_upload_bytes,
        cloud_used_bytes,
        cloud_limit_bytes,
    }
}

pub(super) fn known_quota_sample() -> CloudQuota {
    const MB: u64 = 1024 * 1024;
    CloudQuota::Known {
        used_bytes: 1536 * MB,
        total_bytes: 5120 * MB,
    }
}

fn scope_progress_sample(scope: SyncScope, fraction: f32) -> SyncProgress {
    let usage = sample_usage();
    let total_bytes = usage.selected_bytes(&scope);
    let total_count = (if scope.images { usage.images.count } else { 0 }
        + if scope.clips { usage.clips.count } else { 0 }
        + if scope.videos { usage.videos.count } else { 0 }) as usize;
    let uploaded = ((total_bytes as f64) * fraction as f64) as u64;
    SyncProgress {
        phase: SyncPhase::Uploading,
        items_scanned: total_count,
        files_scanned: 82,
        bytes_scanned: total_bytes,
        items_total: Some(total_count),
        files_total: Some(82),
        bytes_total: Some(total_bytes),
        objects_done: ((82.0 * fraction as f64) as usize).min(82),
        objects_total: Some(82),
        bytes_uploaded: uploaded,
        bytes_upload_total: Some(total_bytes),
        detail: String::new(),
    }
}

/// 运行态旧场景（running / devices 等）统一按已开始门 + 默认范围播种，避免推导出 Disabled。
pub(super) fn running_scope_seed(videos: bool) -> (SyncScope, SyncStartState, CloudQuota) {
    let scope = SyncScope {
        videos,
        ..SyncScope::default()
    };
    (scope, SyncStartState::Started, known_quota_sample())
}

/// 范围/首次同步场景对应的门与配额（纯映射，供 apply 与单测共用）。
pub(super) fn scope_seed_for_kind(
    kind: SceneKind,
    videos: bool,
) -> (SyncScope, SyncStartState, CloudQuota) {
    let mut scope = SyncScope {
        videos,
        ..SyncScope::default()
    };
    let quota = match kind {
        SceneKind::ScopeUnknown => CloudQuota::Unknown,
        _ => known_quota_sample(),
    };
    let start = match kind {
        SceneKind::ScopeChoose | SceneKind::ScopeWarn | SceneKind::ScopeUnknown => {
            SyncStartState::NotStarted
        }
        SceneKind::ScopeDeferred => {
            scope = SyncScope::default();
            SyncStartState::Deferred
        }
        _ => SyncStartState::Started,
    };
    if kind == SceneKind::ScopeWarn {
        scope.videos = true;
    }
    (scope, start, quota)
}

pub(super) fn apply_scope(app: &mut AppView, spec: &str, kind: SceneKind) {
    let backend = value(spec, "cloud_backend").unwrap_or_else(|| "webdav".to_string());
    let cs = &mut app.cloud_sync;
    cs.connection = Some(backend_config(&backend));
    cs.library_id = Some("lib_demo".to_string());
    cs.enabled = true;
    cs.paused = kind == SceneKind::FirstSyncPaused;
    cs.syncing = matches!(kind, SceneKind::FirstSync | SceneKind::FirstSyncPaused);
    cs.testing = false;
    cs.last_failure = match kind {
        SceneKind::FirstSyncBlocked => Some(CloudFailure {
            kind: CloudFailureKind::Quota,
            message: "云端空间已满，请清理空间后再试。".to_string(),
            retryable: false,
        }),
        _ => None,
    };
    cs.backoff_until = None;
    cs.backoff_attempts = 0;
    cs.pending_local_change = false;
    cs.open_conflicts.clear();
    cs.conflict_detail = None;
    cs.history_open = false;
    cs.recent_log.clear();
    cs.last_sync_ms = None;
    cs.last_sync_summary = None;
    cs.skipped_oversize.clear();
    cs.key_hint = None;
    cs.pairing_code = None;
    cs.revealed_connection_key = None;
    let videos = value(spec, "cloud_videos").as_deref().is_some_and(truthy);
    let (scope, start, quota) = scope_seed_for_kind(kind, videos);
    cs.sync_scope = scope;
    cs.sync_start = start;
    cs.sync_videos = scope.videos;
    cs.capacity = Some(sample_capacity(scope, quota));
    cs.capacity_loading = false;
    cs.progress = match kind {
        SceneKind::FirstSync | SceneKind::FirstSyncPaused | SceneKind::FirstSyncBlocked => {
            Some(scope_progress_sample(scope, 0.478))
        }
        _ => None,
    };
    cs.recompute_status();
    let view = cs.scope_view();
    let ui = &mut app.window_controls.cloud_sync_ui;
    ui.reset_for_entry_with_scope(true, &view);
    app.window_controls.cloud_sync_inputs = None;
    app.cloud_sync.selfhost_error = None;
    app.cloud_sync.test_feedback = None;
}
