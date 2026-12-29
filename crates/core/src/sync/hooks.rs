//! 核心写入口的同步记录钩子与脏 ID 恢复。
//!
//! 仅在 `.fullfold/sync/state.db` 存在时工作。写真相源前先把条目 ID 落盘为脏，
//! 成功归档待发变更后再清除；中途崩溃时下次同步/重开只按脏 ID 恢复。

use std::collections::BTreeSet;
use std::path::Path;

use crate::api::{Backend, CoreError, Result};
use crate::backend::Fullfold;
use crate::model::read_item_json;
use crate::sync::install::open_existing_store;
use crate::sync::protocol::{ChangeBody, LIBRARY_ITEM_ID, LibraryConfig};
use crate::sync::state::{PendingChange, SyncStore, collect_attachments, recompute_pending};

/// 是否已显式启用同步（只看状态库文件是否存在）。
pub(crate) fn enabled(ff: &Fullfold) -> bool {
    SyncStore::exists(ff.meta_path())
}

/// 真相源写入前持久化脏条目 ID。
pub(crate) fn mark_dirty_id(ff: &Fullfold, item_id: &str) -> Result<()> {
    if !enabled(ff) {
        return Ok(());
    }
    let library_id = ff.info().id;
    let store = open_existing_store(ff, &library_id)?;
    store.mark_dirty(item_id)
}

/// 新建条目落盘后记录创建变更，并清除脏标记。
pub(crate) fn record_created(ff: &Fullfold, item_dir: &Path) -> Result<()> {
    if !enabled(ff) {
        return Ok(());
    }
    let library_id = ff.info().id;
    let store = open_existing_store(ff, &library_id)?;
    let item = read_item_json(item_dir)?;
    let attachments = collect_attachments(item_dir)?;
    recompute_pending(&store, &item, item_dir, Some(attachments), None)?;
    store.clear_dirty(&item.id)?;
    Ok(())
}

/// 条目元数据或回收站状态落盘后记录增量变更，并清除脏标记。
pub(crate) fn record_updated(ff: &Fullfold, item_dir: &Path) -> Result<()> {
    if !enabled(ff) {
        return Ok(());
    }
    let library_id = ff.info().id;
    let store = open_existing_store(ff, &library_id)?;
    let item = read_item_json(item_dir)?;
    recompute_pending(&store, &item, item_dir, None, None)?;
    store.clear_dirty(&item.id)?;
    Ok(())
}

/// 正文或附件内容落盘后记录新增/替换附件与字段变更，并清除脏标记。
pub(crate) fn record_content_changed(ff: &Fullfold, item_dir: &Path) -> Result<()> {
    record_created(ff, item_dir)
}

/// 图库级配置（文件夹结构、标签定义与样式）落盘后记录待发配置快照。
pub(crate) fn record_library_change(ff: &Fullfold) -> Result<()> {
    if !enabled(ff) {
        return Ok(());
    }
    let store = open_existing_store(ff, &ff.info().id)?;
    let current = ff.current_library_config()?;
    let baseline: Option<LibraryConfig> = match store.get_meta("library_config_base")? {
        Some(raw) => Some(
            serde_json::from_str(&raw)
                .map_err(|error| CoreError::Corrupt(format!("图库配置基线损坏：{error}")))?,
        ),
        None => None,
    };
    let folder_id = |value: &serde_json::Value| {
        value
            .get("id")
            .and_then(|id| id.as_str())
            .map(str::to_string)
    };
    let mut deleted_folders = Vec::new();
    if let Some(base) = &baseline {
        let current_ids: BTreeSet<String> = current.folders.iter().filter_map(&folder_id).collect();
        for value in &base.folders {
            if let Some(id) = folder_id(value)
                && !current_ids.contains(&id)
            {
                deleted_folders.push(id);
            }
        }
    }
    let clean_baseline = baseline.as_ref().map(|base| {
        let mut clean = base.clone();
        clean.deleted_folders.clear();
        clean
    });
    if let Some(base) = &clean_baseline {
        if *base == current && deleted_folders.is_empty() {
            store.delete_pending(LIBRARY_ITEM_ID)?;
            return Ok(());
        }
    } else if ff.library_config_is_empty()? {
        let json = serde_json::to_string(&current)
            .map_err(|error| CoreError::Corrupt(format!("图库配置基线序列化失败：{error}")))?;
        store.set_meta("library_config_base", &json)?;
        store.delete_pending(LIBRARY_ITEM_ID)?;
        return Ok(());
    }
    let mut config = current;
    config.deleted_folders = deleted_folders;
    let existing = store.get_pending(LIBRARY_ITEM_ID)?;
    let (stamp, device_version) = match existing {
        Some(PendingChange {
            stamp,
            device_version,
            ..
        }) => (stamp, device_version),
        None => store.allocate_stamp()?,
    };
    store.put_pending(
        LIBRARY_ITEM_ID,
        &PendingChange {
            stamp,
            device_version,
            body: ChangeBody::Library { config },
        },
    )
}

/// 按落盘脏 ID 恢复本地变更；失败操作（条目不存在或与基线一致）不会产生待发记录。
pub(crate) fn recover_dirty(ff: &Fullfold) -> Result<()> {
    if !enabled(ff) {
        return Ok(());
    }
    let library_id = ff.info().id;
    let store = open_existing_store(ff, &library_id)?;
    let ids = store.dirty_ids()?;
    for item_id in ids {
        match ff.locate(&item_id) {
            Ok(located) => {
                let item = read_item_json(&located.dir)?;
                // 只扫描这一个脏条目的附件，补回正文/附件写到一半崩溃的增量。
                let scanned = collect_attachments(&located.dir)?;
                recompute_pending(&store, &item, &located.dir, Some(scanned), None)?;
                store.clear_dirty(&item_id)?;
            }
            Err(CoreError::NotFound(_)) => {
                store.clear_dirty(&item_id)?;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
