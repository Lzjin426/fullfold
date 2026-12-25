//! Catalog 发布链路：主同步成功后增量上传预览/分片并 CAS 发布 manifest。
//!
//! 任何失败（不支持、网络、冲突放弃、坏源）都只静默跳过，绝不影响主同步结果；
//! 增量状态（已上传内容地址与上次 manifest etag）位于库外
//! `<config_dir>/sync/libraries/<library_id>/catalog-state.json`。

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::sync::catalog::{
    build_catalog_scoped, canonical_manifest_json, canonical_shard_json, catalog_scope_includes,
    parse_catalog_manifest, parse_catalog_shard, validate_catalog_manifest, CatalogItemKind,
    CatalogManifest, CatalogShardRef,
};
use crate::sync::scope::SyncScope;
use crate::sync::protocol::{is_valid_sha256_hex, sha256_hex, ObjectKey};
use crate::sync::remote::{CatalogPutOutcome, RemoteError, RemoteErrorKind, SyncRemote};
use crate::sync::state::SyncPaths;
use crate::util::atomic_write_json;

/// catalog 发布增量状态的 schema 版本。
pub const CATALOG_PUBLISH_STATE_VERSION: u32 = 1;
/// Worker manifest CAS 冲突后的最大重试次数（不含首次尝试）。
pub const MAX_CATALOG_CAS_RETRIES: usize = 3;

/// 库外 catalog 增量发布状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogPublishState {
    /// schema 版本，当前为 1。
    pub v: u32,
    /// 已成功上传到 `o/<sha256>` 的预览图与分片内容地址集合。
    pub uploaded_blobs: BTreeSet<String>,
    /// 最近一次成功发布的 manifest etag（仅成功写入后更新）。
    pub last_manifest_etag: Option<String>,
    /// 上次发布时的远端身份指纹（不含密钥）；换远端即重置增量缓存。
    #[serde(default)]
    pub remote_fingerprint: String,
}

impl Default for CatalogPublishState {
    fn default() -> Self {
        Self {
            v: CATALOG_PUBLISH_STATE_VERSION,
            uploaded_blobs: BTreeSet::new(),
            last_manifest_etag: None,
            remote_fingerprint: String::new(),
        }
    }
}

impl CatalogPublishState {
    fn load(path: &Path) -> Self {
        let Ok(bytes) = fs::read(path) else {
            return Self::default();
        };
        let mut state: Self = serde_json::from_slice(&bytes).unwrap_or_default();
        if state.v != CATALOG_PUBLISH_STATE_VERSION {
            return Self::default();
        }
        state
            .uploaded_blobs
            .retain(|sha| is_valid_sha256_hex(sha));
        state
    }

    fn save(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = atomic_write_json(path, self);
    }
}

enum ManifestPublish {
    Published(String),
    Skipped,
}

/// 主同步成功后的尽力发布入口：永不返回错误，任何 catalog 失败都静默跳过。
pub(crate) fn publish_catalog_best_effort(
    root: &Path,
    library_id: &str,
    paths: &SyncPaths,
    remote: &dyn SyncRemote,
    now_ms: i64,
    scope: &SyncScope,
) {
    if remote.is_cancelled() {
        return;
    }
    // 库身份：自部署 Worker 的服务端 library_id 与本地 id 不同（旧 Worker 无路由 → 跳过）。
    let Ok(catalog_library_id) = remote.catalog_library_id(library_id) else {
        return;
    };
    if remote.is_cancelled() {
        return;
    }
    // 能力探测优先：默认实现 / 旧 Worker / 读取失败一律直接跳过，不产生任何多余上传。
    let remote_manifest = match remote.get_catalog_manifest() {
        Ok(manifest) => manifest,
        Err(_) => return,
    };
    if remote.is_cancelled() {
        return;
    }
    let Ok(built) = build_catalog_scoped(root, &catalog_library_id, now_ms, scope) else {
        return;
    };
    // 尽量保留远端既有未选分类的 catalog 条目：仅沿用「整片全部属于未选分类」的旧分片
    // 引用（不重传旧分片、不读取/生成/上传未选预览）；混合分片由所选范围新分片替换。
    let mut manifest = built.manifest.clone();
    if let Some(remote_manifest) = &remote_manifest {
        if let Ok(old) =
            parse_catalog_manifest(&remote_manifest.manifest_bytes, Some(&catalog_library_id))
        {
            let mut preserved: Vec<CatalogShardRef> = Vec::new();
            let mut preserved_items = 0i64;
            for reference in &old.shards {
                if manifest.shards.iter().any(|item| item.sha256 == reference.sha256) {
                    continue;
                }
                let Ok(Some(bytes)) = remote.get_object(&ObjectKey::Blob(reference.sha256.clone()))
                else {
                    continue;
                };
                let Ok(shard) = parse_catalog_shard(&bytes, Some(&catalog_library_id)) else {
                    continue;
                };
                if shard.items.is_empty() {
                    continue;
                }
                let all_unselected = shard.items.iter().all(|item| {
                    let kind = match item.kind {
                        crate::sync::catalog::CatalogItemKind::Image => CatalogItemKind::Image,
                        crate::sync::catalog::CatalogItemKind::Article => CatalogItemKind::Article,
                        crate::sync::catalog::CatalogItemKind::Video => CatalogItemKind::Video,
                    };
                    !catalog_scope_includes(scope, kind)
                });
                if all_unselected && !preserved.iter().any(|r| r.sha256 == reference.sha256) {
                    preserved_items += shard.items.len() as i64;
                    preserved.push(reference.clone());
                }
            }
            manifest.shards.extend(preserved);
            manifest.item_count += preserved_items;
            if validate_catalog_manifest(&manifest, Some(&catalog_library_id)).is_err() {
                manifest = built.manifest.clone();
            }
        }
    }
    let state_path = paths.catalog_state_path();
    let mut state = CatalogPublishState::load(&state_path);
    let fingerprint = remote.catalog_remote_fingerprint();
    if !fingerprint.is_empty() {
        // 远端身份变化（切换后端/地址/桶/前缀/目录）→ 旧缓存不再可信，全部重传。
        if !state.remote_fingerprint.is_empty() && state.remote_fingerprint != fingerprint {
            state.uploaded_blobs.clear();
            state.last_manifest_etag = None;
        }
        state.remote_fingerprint = fingerprint;
    }
    if remote_manifest.is_none() {
        // 远端尚无 manifest（新远端或被清空）：即使指纹相同也要强制重传全部 blob。
        state.uploaded_blobs.clear();
        state.last_manifest_etag = None;
    }

    let mut referenced: BTreeSet<String> = built.previews.keys().cloned().collect();
    for reference in &built.manifest.shards {
        referenced.insert(reference.sha256.clone());
    }

    let mut blobs_ok = true;
    'upload: {
        for (sha, bytes) in &built.previews {
            if remote.is_cancelled() {
                break 'upload;
            }
            if state.uploaded_blobs.contains(sha) {
                continue;
            }
            match remote.put_object(&ObjectKey::Blob(sha.clone()), bytes) {
                Ok(()) => {
                    state.uploaded_blobs.insert(sha.clone());
                }
                Err(_) => {
                    blobs_ok = false;
                }
            }
        }
        if built.shards.len() != built.manifest.shards.len() {
            blobs_ok = false;
        }
        for (shard, reference) in built.shards.iter().zip(built.manifest.shards.iter()) {
            let bytes = canonical_shard_json(shard).into_bytes();
            if bytes.is_empty()
                || bytes.len() as i64 != reference.bytes
                || sha256_hex(&bytes) != reference.sha256
            {
                blobs_ok = false;
                continue;
            }
            if state.uploaded_blobs.contains(&reference.sha256) {
                continue;
            }
            if remote.is_cancelled() {
                break 'upload;
            }
            match remote.put_object(&ObjectKey::Blob(reference.sha256.clone()), &bytes) {
                Ok(()) => {
                    state.uploaded_blobs.insert(reference.sha256.clone());
                }
                Err(_) => {
                    blobs_ok = false;
                }
            }
        }
        // 发布顺序：仅当全部预览与分片请求成功后才写 manifest；否则下次同步重试补齐。
        if blobs_ok && !remote.is_cancelled() {
            let manifest_bytes = canonical_manifest_json(&manifest).into_bytes();
            if let ManifestPublish::Published(etag) = publish_manifest_with_cas(
                remote,
                &manifest,
                &manifest_bytes,
                state.last_manifest_etag.as_deref(),
            ) {
                state.last_manifest_etag = Some(etag);
            }
        }
    }
    // 状态只保留当前目录仍引用的内容地址，避免历史条目无限累积。
    state.uploaded_blobs.retain(|sha| referenced.contains(sha));
    state.v = CATALOG_PUBLISH_STATE_VERSION;
    state.save(&state_path);
}

fn publish_manifest_with_cas(
    remote: &dyn SyncRemote,
    manifest: &CatalogManifest,
    manifest_bytes: &[u8],
    last_etag: Option<&str>,
) -> ManifestPublish {
    let mut expected: Option<String> = last_etag.map(str::to_string);
    let mut retries = 0usize;
    loop {
        if remote.is_cancelled() {
            return ManifestPublish::Skipped;
        }
        match remote.put_catalog_manifest(manifest_bytes, expected.as_deref()) {
            Ok(CatalogPutOutcome::Stored { etag }) => {
                let etag = if etag.trim().is_empty() {
                    sha256_hex(manifest_bytes)
                } else {
                    etag
                };
                return ManifestPublish::Published(etag);
            }
            Ok(CatalogPutOutcome::Conflict { .. }) => {}
            Err(RemoteError {
                kind: RemoteErrorKind::Unsupported,
            }) => return ManifestPublish::Skipped,
            Err(_) => return ManifestPublish::Skipped,
        }
        if retries >= MAX_CATALOG_CAS_RETRIES {
            return ManifestPublish::Skipped;
        }
        retries += 1;
        let current = match remote.get_catalog_manifest() {
            Ok(current) => current,
            Err(_) => return ManifestPublish::Skipped,
        };
        match current {
            None => expected = None,
            Some(current) => {
                if let Ok(remote_manifest) = parse_catalog_manifest(&current.manifest_bytes, None) {
                    if remote_manifest.library_id == manifest.library_id
                        && remote_manifest.generated_at_ms >= manifest.generated_at_ms
                    {
                        // 他人已发布同样新或更新的同库清单：放弃，不覆盖。
                        return ManifestPublish::Skipped;
                    }
                }
                expected = Some(current.etag);
            }
        }
    }
}
