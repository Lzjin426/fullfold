//! 连接持久化事务（`cloud_sync` 的细分模块）：先落盘待选范围状态，再写凭据/连接。

#![cfg(not(target_family = "wasm"))]

use std::sync::atomic::Ordering;
use std::sync::Arc;

use fullfold_core::sync::{LibrarySyncState, SyncScope, SyncStartState};

use super::cloud_sync::CloudSyncContext;
use crate::state::cloud_sync::{
    load_connection, save_connection, secret_account_for, write_persisted_failure,
    CloudConnectionConfig, CloudSecret,
};

pub(super) fn persist_connection(
    ctx: &CloudSyncContext,
    config: &CloudConnectionConfig,
    secret: &CloudSecret,
    _sync_videos: bool,
) -> Result<CloudConnectionConfig, String> {
    let normalized = (*config).clone().normalized();
    let config = &normalized;
    config.validate()?;
    secret.validate_for(config.kind())?;
    let new_account = secret_account_for(ctx.edition, &ctx.library_id, config);
    let encoded = secret.to_store_string()?;
    let old_connection = load_connection(&ctx.config_dir, &ctx.library_id);
    let old_account = old_connection
        .as_ref()
        .map(|old| secret_account_for(ctx.edition, &ctx.library_id, old));
    let same_account = old_account.as_deref() == Some(new_account.as_str());
    let old_raw = old_account
        .as_ref()
        .and_then(|account| ctx.store.load(account).ok().flatten());
    if let Err(error) = ctx.store.save(&new_account, &encoded) {
        return Err(format!("保存云同步凭据失败：{error}"));
    }
    let mut old_secret_removed = false;
    if let Some(old_account) = old_account.as_deref() {
        if !same_account {
            if let Err(error) = ctx.store.delete(old_account) {
                let _ = ctx.store.delete(&new_account);
                return Err(format!(
                    "删除旧连接凭据失败：{error}（已保留原连接，请重试）"
                ));
            }
            old_secret_removed = true;
        }
    }
    let paths = ctx.paths();
    let state_path = paths.state_path();
    let old_state_bytes = std::fs::read(&state_path).ok();
    let restore_state = |old: &Option<Vec<u8>>| match old {
        Some(bytes) => {
            if let Some(parent) = state_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(&state_path, bytes);
        }
        None => {
            let _ = std::fs::remove_file(&state_path);
        }
    };
    let rollback_secret = |store: &Arc<dyn crate::platform::secrets::SecretStore>| {
        let _ = store.delete(&new_account);
        if same_account {
            if let Some(raw) = old_raw.as_deref() {
                let _ = store.save(&new_account, raw);
            }
        } else if old_secret_removed {
            if let (Some(old_account), Some(raw)) = (old_account.as_deref(), old_raw.as_deref()) {
                let _ = store.save(old_account, raw);
            }
        }
    };
    // 先落盘「待选范围」状态（失败不放行、不留下已连接+旧 Started）。
    let mut state = paths
        .load_state()
        .unwrap_or_else(|_| LibrarySyncState::new(ctx.library_id.clone()));
    state.sync_enabled = true;
    state.paused = false;
    state.sync_scope = SyncScope::default();
    state.sync_start = SyncStartState::NotStarted;
    state.last_error = None;
    // 新连接/更换存储：清旧存储的最近同步时间与摘要，首次同步区块不被旧 last_sync 隐藏
    //（保留 log/history/基线/墓碑，供审计与防误删）。
    state.last_sync_ms = None;
    state.last_sync_summary = None;
    state.skipped_oversize.clear();
    write_persisted_failure(&mut state, None, None, 0);
    if let Err(error) = paths.save_state(&state) {
        rollback_secret(&ctx.store);
        return Err(format!("保存同步状态失败：{error}（已保留原连接，请重试）"));
    }
    if let Err(error) = save_connection(&ctx.config_dir, &ctx.library_id, config) {
        restore_state(&old_state_bytes);
        rollback_secret(&ctx.store);
        return Err(format!("保存连接配置失败：{error}"));
    }
    let _ = ctx.paths().clear_progress();
    // 新连接已生效且持久化 paused=false：同步清除本次运行的暂停令牌，
    // 避免暂停态下更换存储/部署完成后后续同步仍被零网络拦截。
    ctx.pause.store(false, Ordering::SeqCst);
    Ok(normalized)
}

