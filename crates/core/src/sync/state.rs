//! 设备本地同步状态（SQLite，按条目 ID 存储）。
//!
//! 状态只落在 `.fullfold/sync/state.db`，不进入 `item.json` 或 `library.json`。
//! 基线、待发变更、游标、脏 ID 与进行中批次进度都按主键读写，日常改名不会
//! 加载整库基线或无关条目；状态写入随图库写锁串行。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use crate::api::{CoreError, Highlight, ImageNote, ItemStatus, Result, VideoNote};
use crate::model::ItemInlineImage;
use crate::model::{ItemJson, read_item_json};
use crate::sync::protocol::{
    AttachmentRef, ChangeBase, ChangeBody, ChangeFields, FieldChange, LIBRARY_ITEM_ID,
    LibraryConfig, PURGE_ITEM_ID, RemoteBatch, SYNC_PROTOCOL, SYNC_PROTOCOL_LATEST,
    SYNCED_FIELDS, TitleValue, protocol_supported, validate_attachment_path, validate_device_id,
    validate_item_id, validate_library_id, validate_sha256,
};
use crate::util::{hex_lower, new_id, normalize_tags, sha256_file};

/// 同步状态数据库相对图库元数据目录的路径。
pub(crate) const DB_REL_PATH: &str = "sync/state.db";
pub(crate) const LIBRARY_CONFIG_BASE: &str = "library_config_base";

#[derive(Serialize, Deserialize)]
pub(super) struct PurgedRecoveryHead {
    pub seq: u64,
    pub change_id: String,
}

fn purged_recovery_head_key(item_id: &str, device_id: &str) -> String {
    format!("purged_recovery_head:{item_id}:{device_id}")
}

fn read_purged_recovery_head(
    conn: &Connection,
    key: &str,
) -> Result<Option<PurgedRecoveryHead>> {
    get_meta_conn(conn, key)?
        .map(|raw| serde_json::from_str(&raw).map_err(|error| {
            CoreError::Corrupt(format!("同步恢复基线损坏：{error}"))
        }))
        .transpose()
}

const INFLIGHT_LIBRARY_ARCHIVED: &str = "inflight_library_archived";

/// 冲突索引版本；索引可随时由基线/待发重建，不承载唯一真相。
const CONFLICT_INDEX_VERSION_KEY: &str = "conflict_index_version";
const CONFLICT_INDEX_VERSION: &str = "1";

const INFLIGHT_ATTACHMENTS_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS inflight_attachments(
    sha256 TEXT PRIMARY KEY,
    payload BLOB NOT NULL
);";

/// 标题冲突候选（按条目 ID 定向查询，不回扫全部基线/待发）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TitleConflictCandidate {
    pub item_id: String,
    pub pending_title: Option<String>,
    pub pending_originals: Vec<String>,
    pub baseline_title: Option<String>,
    pub baseline_originals: Vec<String>,
}

/// 附件冲突副本候选（相对条目目录的已登记路径）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttachmentConflictCandidate {
    pub item_id: String,
    pub relative_path: String,
}

/// 本地同步冲突索引快照。
#[derive(Debug, Clone, Default)]
pub(crate) struct ConflictCandidates {
    pub titles: Vec<TitleConflictCandidate>,
    pub attachments: Vec<AttachmentConflictCandidate>,
}

/// 单条目的已同步基线（只保留可合并字段与版本戳）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BaselineItem {
    /// 基线标题展示文本。
    pub title: String,
    /// 基线标题的结构化冲突原稿（若该标题由同步冲突合并产生）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_conflict: Option<Vec<String>>,
    /// 基线标签（已归一化）。
    pub tags: Vec<String>,
    /// 基线回收站状态。
    pub deleted_at: Option<String>,
    /// 标题字段最后写入的版本戳。
    pub title_version: Option<String>,
    /// 标签字段最后写入的版本戳。
    pub tags_version: Option<String>,
    /// 回收站字段最后写入的版本戳。
    pub deleted_version: Option<String>,
    /// 创建该条目的版本戳。
    pub create_stamp: Option<String>,
    /// 其余同步字段的基线值。
    #[serde(default)]
    pub fields: BTreeMap<String, serde_json::Value>,
    /// 其余同步字段最后写入的版本戳。
    #[serde(default)]
    pub field_versions: BTreeMap<String, String>,
    /// 已知附件清单（路径 -> 内容哈希），用于检测正文/配图变更。
    #[serde(default)]
    pub attachments: Vec<AttachmentRef>,
}

impl BaselineItem {
    pub(crate) fn from_local_item(item: &ItemJson) -> Self {
        Self {
            title: item.title.clone(),
            title_conflict: None,
            tags: normalize_tags(&item.tags),
            deleted_at: item.deleted_at.clone(),
            title_version: None,
            tags_version: None,
            deleted_version: None,
            create_stamp: None,
            fields: BTreeMap::new(),
            field_versions: BTreeMap::new(),
            attachments: Vec::new(),
        }
    }

    /// 从本地条目生成完整基线（创建/首次记录）。
    pub(crate) fn from_item_full(
        item: &ItemJson,
        stamp: &str,
        attachments: Vec<AttachmentRef>,
    ) -> Result<Self> {
        let mut baseline = Self::from_local_item(item);
        baseline.title_version = Some(stamp.to_string());
        baseline.tags_version = Some(stamp.to_string());
        baseline.deleted_version = Some(stamp.to_string());
        baseline.create_stamp = Some(stamp.to_string());
        for key in SYNCED_FIELDS {
            baseline
                .fields
                .insert((*key).to_string(), synced_field_value(item, key)?);
            baseline
                .field_versions
                .insert((*key).to_string(), stamp.to_string());
        }
        baseline.attachments = attachments;
        Ok(baseline)
    }
}

/// 本地待发变更（每个条目最多一条，始终表示“本地当前值 vs 基线”的差量）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PendingChange {
    /// 稳定版本戳；在待发期间合并编辑时保持不变。
    pub stamp: String,
    /// 设备本地版本号。
    pub device_version: u64,
    /// 变更载荷。
    pub body: ChangeBody,
}

/// 设备本地同步状态库。
pub(crate) struct SyncStore {
    conn: Connection,
    library_id: String,
    device_id: String,
    protocol: u32,
}

impl SyncStore {
    /// 本地状态数据库路径。
    pub(crate) fn db_path(meta_dir: &Path) -> PathBuf {
        meta_dir.join(DB_REL_PATH)
    }

    /// 是否已显式启用同步。
    pub(crate) fn exists(meta_dir: &Path) -> bool {
        Self::db_path(meta_dir).is_file()
    }

    /// 首次启用：创建库、元信息与既有条目的初始待发创建变更。
    pub(crate) fn create_initialized(
        meta_dir: &Path,
        library_id: &str,
        device_id: &str,
        install_id: &str,
        protocol: u32,
        initial: Vec<(String, ChangeBody)>,
    ) -> Result<Self> {
        if !protocol_supported(protocol) {
            return Err(CoreError::Unsupported(format!(
                "不支持的同步协议版本：{protocol}（本机仅支持 {SYNC_PROTOCOL}）"
            )));
        }
        validate_library_id(library_id)?;
        validate_device_id(device_id)?;
        if install_id.is_empty() {
            return Err(CoreError::Unsupported(
                "缺少本机同步安装标识，无法创建同步状态".to_string(),
            ));
        }
        let path = Self::db_path(meta_dir);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(&path)?;
        Self::configure(&conn)?;
        Self::init_schema(&conn)?;
        let store = Self {
            conn,
            library_id: library_id.to_string(),
            device_id: device_id.to_string(),
            protocol,
        };
        let tx = store.conn.unchecked_transaction()?;
        set_meta_conn(&tx, "protocol", &protocol.to_string())?;
        set_meta_conn(&tx, "library_id", library_id)?;
        set_meta_conn(&tx, "device_id", device_id)?;
        set_meta_conn(&tx, "install_binding", &install_binding(install_id))?;
        set_meta_conn(&tx, "device_binding", &device_binding(meta_dir, install_id))?;
        let mut version = 1u64;
        for (item_id, body) in initial {
            let stamp = format!("{device_id}-{version}");
            let pending = PendingChange {
                stamp,
                device_version: version,
                body,
            };
            let json = encode_pending(&pending)?;
            tx.execute(
                "INSERT OR REPLACE INTO pending(item_id, body) VALUES(?1, ?2)",
                params![item_id, json],
            )?;
            Self::refresh_conflict_index_tx(&tx, &item_id)?;
            version = version.saturating_add(1);
        }
        set_meta_conn(&tx, "next_device_version", &version.to_string())?;
        set_meta_conn(&tx, "next_batch_seq", "1")?;
        set_meta_conn(&tx, CONFLICT_INDEX_VERSION_KEY, CONFLICT_INDEX_VERSION)?;
        tx.commit()?;
        Ok(store)
    }

    /// 打开已启用的状态库，并校验协议版本与图库身份。
    pub(crate) fn open_existing(
        meta_dir: &Path,
        library_id: &str,
        install_id: &str,
    ) -> Result<Self> {
        if install_id.is_empty() {
            return Err(CoreError::Unsupported(
                "缺少本机同步安装标识，无法确认设备身份".to_string(),
            ));
        }
        let path = Self::db_path(meta_dir);
        let conn = Connection::open(&path)?;
        Self::configure(&conn)?;
        let protocol = get_meta_conn(&conn, "protocol")?
            .ok_or_else(|| CoreError::Corrupt("同步状态缺少协议版本".to_string()))?
            .parse::<u32>()
            .map_err(|_| CoreError::Corrupt("同步状态协议版本非法".to_string()))?;
        if protocol > SYNC_PROTOCOL_LATEST {
            return Err(CoreError::Unsupported(format!(
                "本地同步状态版本过高：{protocol}（本机仅支持 {SYNC_PROTOCOL}）"
            )));
        }
        if !protocol_supported(protocol) {
            return Err(CoreError::Unsupported(format!(
                "不支持的本地同步状态版本：{protocol}"
            )));
        }
        let bound_library = get_meta_conn(&conn, "library_id")?
            .ok_or_else(|| CoreError::Corrupt("同步状态缺少图库身份".to_string()))?;
        if bound_library != library_id {
            return Err(CoreError::Corrupt(format!(
                "同步状态绑定图库 {bound_library}，与当前图库 {library_id} 不一致"
            )));
        }
        let device_id = get_meta_conn(&conn, "device_id")?
            .ok_or_else(|| CoreError::Corrupt("同步状态缺少设备 ID".to_string()))?;
        validate_device_id(&device_id)?;
        let mut store = Self {
            conn,
            library_id: library_id.to_string(),
            device_id,
            protocol,
        };
        if store.get_meta_u64("next_device_version")?.is_none()
            || store.get_meta_u64("next_batch_seq")?.is_none()
        {
            return Err(CoreError::Corrupt("同步状态缺少计数元信息".to_string()));
        }
        let expected_install = install_binding(install_id);
        let fingerprint = device_binding(meta_dir, install_id);
        // 身份不明（缺任一绑定元信息）时宁可拒绝，也不能静默沿用他人设备身份。
        let saved_install = store.get_meta("install_binding")?;
        let saved_device = store.get_meta("device_binding")?;
        let conflict_index_ready = conflict_index_ready(&store.conn)?;
        let has_snapshots: bool = store.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'inflight_attachments')",
            [],
            |row| row.get(0),
        )?;
        if !has_snapshots {
            store.conn.execute_batch(INFLIGHT_ATTACHMENTS_SCHEMA)?;
        }
        match (saved_install, saved_device) {
            (Some(saved_install), Some(saved_device)) => {
                if saved_install != expected_install || saved_device != fingerprint {
                    if !conflict_index_ready {
                        Self::init_schema(&store.conn)?;
                    }
                    store.rebind_copied_library(&fingerprint, &expected_install)?;
                }
            }
            _ => {
                return Err(CoreError::Corrupt(
                    "同步状态缺少完整的本机安装/图库实例绑定，无法确认设备身份".to_string(),
                ));
            }
        }
        if !conflict_index_ready {
            Self::init_schema(&store.conn)?;
            Self::rebuild_conflict_index(&store.conn)?;
        }
        Ok(store)
    }

    /// 复制整库或换机后检测到安装/路径指纹变化：分配新设备 ID、重置批次序号并重排待发版本戳。
    fn rebind_copied_library(
        &mut self,
        fingerprint: &str,
        install_fingerprint: &str,
    ) -> Result<()> {
        let new_device = new_id("dev");
        let tx = self.conn.unchecked_transaction()?;
        // 进行中批次先折回待发，避免复制件继续冒用旧设备的批次。
        if let Some((_, batch_json)) = tx
            .query_row("SELECT seq, batch FROM inflight WHERE id = 1", [], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .optional()?
        {
            let batch: RemoteBatch = serde_json::from_str(&batch_json)
                .map_err(|error| CoreError::Corrupt(format!("同步进行中批次损坏：{error}")))?;
            let archived = get_meta_conn(&tx, INFLIGHT_LIBRARY_ARCHIVED)?;
            for change in batch.changes {
                if change.item_id == LIBRARY_ITEM_ID
                    && archived.as_deref() == Some(change.change_id.as_str())
                {
                    // 配置已发布并归档，只剩可重建的目录待更新；复制后不得重发旧配置。
                    continue;
                }
                // 进行中批次是推送开始时的旧快照；若同一条目在等待期间又编辑出了
                // 新的待发变更，必须保留新稿，绝不能用旧批次覆盖。
                let has_newer: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM pending WHERE item_id = ?1",
                        params![change.item_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                if has_newer.is_some() {
                    continue;
                }
                let pending = PendingChange {
                    stamp: String::new(),
                    device_version: 0,
                    body: change.body,
                };
                let raw = serde_json::to_string(&pending)
                    .map_err(|error| CoreError::Corrupt(format!("待发序列化失败：{error}")))?;
                tx.execute(
                    "INSERT INTO pending(item_id, body) VALUES(?1, ?2)",
                    params![change.item_id, raw],
                )?;
            }
            tx.execute("DELETE FROM inflight_progress", [])?;
            tx.execute("DELETE FROM inflight_attachments", [])?;
            tx.execute("DELETE FROM inflight", [])?;
            tx.execute("DELETE FROM meta WHERE key = ?1", [INFLIGHT_LIBRARY_ARCHIVED])?;
        }
        let rows: Vec<(String, String)> = {
            let mut stmt = tx.prepare("SELECT item_id, body FROM pending ORDER BY item_id")?;
            let mapped = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            mapped.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let mut version = 1u64;
        for (item_id, raw) in rows {
            let mut pending: PendingChange = serde_json::from_str(&raw)
                .map_err(|error| CoreError::Corrupt(format!("同步待发变更损坏：{error}")))?;
            pending.stamp = format!("{new_device}-{version}");
            pending.device_version = version;
            version = version.saturating_add(1);
            let body = serde_json::to_string(&pending)
                .map_err(|error| CoreError::Corrupt(format!("待发序列化失败：{error}")))?;
            tx.execute(
                "UPDATE pending SET body = ?2 WHERE item_id = ?1",
                params![item_id, body],
            )?;
        }
        set_meta_conn(&tx, "device_id", &new_device)?;
        set_meta_conn(&tx, "install_binding", install_fingerprint)?;
        set_meta_conn(&tx, "device_binding", fingerprint)?;
        set_meta_conn(&tx, "next_device_version", &version.to_string())?;
        set_meta_conn(&tx, "next_batch_seq", "1")?;
        let pending_ids: Vec<String> = {
            let mut stmt = tx.prepare("SELECT item_id FROM pending ORDER BY item_id")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        for item_id in pending_ids {
            Self::refresh_conflict_index_tx(&tx, &item_id)?;
        }
        tx.commit()?;
        self.device_id = new_device;
        Ok(())
    }

    fn configure(conn: &Connection) -> Result<()> {
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        Ok(())
    }

    fn init_schema(conn: &Connection) -> Result<()> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta(
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS baseline(
                item_id TEXT PRIMARY KEY,
                body TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS pending(
                item_id TEXT PRIMARY KEY,
                body TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS cursors(
                device_id TEXT PRIMARY KEY,
                seq INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS inflight(
                id INTEGER PRIMARY KEY CHECK(id = 1),
                seq INTEGER NOT NULL,
                batch TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS inflight_progress(
                sha256 TEXT PRIMARY KEY
            );
            CREATE TABLE IF NOT EXISTS dirty(
                item_id TEXT PRIMARY KEY
            );
            CREATE TABLE IF NOT EXISTS blocked(
                item_id TEXT PRIMARY KEY,
                reason TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS conflict_index(
                item_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                path TEXT NOT NULL,
                pending_title TEXT,
                pending_originals TEXT NOT NULL,
                baseline_title TEXT,
                baseline_originals TEXT NOT NULL,
                PRIMARY KEY(item_id, kind, path)
            );",
        )?;
        conn.execute_batch(INFLIGHT_ATTACHMENTS_SCHEMA)?;
        Ok(())
    }

    pub(crate) fn device_id(&self) -> &str {
        &self.device_id
    }

    /// 本图库实际使用的同步协议版本（打开/创建后不可静默变更）。
    pub(crate) fn protocol(&self) -> u32 {
        self.protocol
    }

    pub(crate) fn get_meta(&self, key: &str) -> Result<Option<String>> {
        get_meta_conn(&self.conn, key)
    }

    pub(crate) fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        set_meta_conn(&self.conn, key, value)
    }

    fn get_meta_u64(&self, key: &str) -> Result<Option<u64>> {
        self.get_meta(key)?
            .map(|value| {
                value
                    .parse::<u64>()
                    .map_err(|_| CoreError::Corrupt(format!("同步元信息 {key} 非法")))
            })
            .transpose()
    }

    pub(crate) fn next_batch_seq(&self) -> Result<u64> {
        self.get_meta_u64("next_batch_seq")?
            .ok_or_else(|| CoreError::Corrupt("同步状态缺少批次计数".to_string()))
    }

    pub(crate) fn allocate_stamp(&self) -> Result<(String, u64)> {
        let tx = self.conn.unchecked_transaction()?;
        let version = get_meta_conn(&tx, "next_device_version")?
            .ok_or_else(|| CoreError::Corrupt("同步状态缺少设备版本计数".to_string()))?
            .parse::<u64>()
            .map_err(|_| CoreError::Corrupt("同步设备版本计数非法".to_string()))?;
        set_meta_conn(
            &tx,
            "next_device_version",
            &version.saturating_add(1).to_string(),
        )?;
        tx.commit()?;
        Ok((format!("{}-{}", self.device_id, version), version))
    }

    /// 状态快照（只读查询）。
    pub(crate) fn status(&self) -> Result<crate::sync::SyncStatus> {
        let pending_changes: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM pending", [], |row| row.get(0))?;
        let blocked_changes: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM blocked", [], |row| row.get(0))?;
        let inflight_seq: Option<i64> = self
            .conn
            .query_row("SELECT seq FROM inflight WHERE id = 1", [], |row| {
                row.get(0)
            })
            .optional()?;
        let inflight_seq = inflight_seq.map(|seq| seq.max(0) as u64);
        Ok(crate::sync::SyncStatus {
            enabled: true,
            library_id: Some(self.library_id.clone()),
            device_id: Some(self.device_id.clone()),
            pending_changes: pending_changes as usize,
            blocked_changes: blocked_changes as usize,
            inflight_seq,
            next_batch_seq: self.next_batch_seq()?,
            cursors: self.cursors()?,
        })
    }

    pub(crate) fn cursors(&self) -> Result<BTreeMap<String, u64>> {
        let mut stmt = self.conn.prepare("SELECT device_id, seq FROM cursors ORDER BY device_id")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?.max(0) as u64))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 本机/远端清空操作登记过的全部条目 ID（meta `local_purge:*`）。
    pub(crate) fn locally_purged_ids(&self) -> Result<BTreeSet<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT key FROM meta WHERE key LIKE 'local_purge:%'")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut ids = BTreeSet::new();
        for row in rows {
            let key = row?;
            if let Some(id) = key.strip_prefix("local_purge:") {
                if !id.is_empty() {
                    ids.insert(id.to_string());
                }
            }
        }
        Ok(ids)
    }

    /// 将 WAL 内容刷入主库文件，便于合并准备/回滚时做本地状态文件快照。
    pub(crate) fn checkpoint(&self) -> Result<()> {
        self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    pub(crate) fn get_baseline(&self, item_id: &str) -> Result<Option<BaselineItem>> {
        let body: Option<String> = self
            .conn
            .query_row(
                "SELECT body FROM baseline WHERE item_id = ?1",
                params![item_id],
                |row| row.get(0),
            )
            .optional()?;
        body.map(|text| {
            serde_json::from_str(&text)
                .map_err(|error| CoreError::Corrupt(format!("同步基线损坏：{error}")))
        })
        .transpose()
    }

    fn put_baselines_tx(
        tx: &rusqlite::Transaction<'_>,
        baselines: &[(String, BaselineItem)],
    ) -> Result<()> {
        for (item_id, baseline) in baselines {
            let body = serde_json::to_string(baseline)
                .map_err(|error| CoreError::Corrupt(format!("同步基线序列化失败：{error}")))?;
            tx.execute(
                "INSERT OR REPLACE INTO baseline(item_id, body) VALUES(?1, ?2)",
                params![item_id, body],
            )?;
        }
        Ok(())
    }

    pub(crate) fn get_pending(&self, item_id: &str) -> Result<Option<PendingChange>> {
        let body: Option<String> = self
            .conn
            .query_row(
                "SELECT body FROM pending WHERE item_id = ?1",
                params![item_id],
                |row| row.get(0),
            )
            .optional()?;
        body.map(|text| {
            serde_json::from_str(&text)
                .map_err(|error| CoreError::Corrupt(format!("同步待发变更损坏：{error}")))
        })
        .transpose()
    }

    pub(crate) fn put_pending(&self, item_id: &str, pending: &PendingChange) -> Result<()> {
        let body = encode_pending(pending)?;
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO pending(item_id, body) VALUES(?1, ?2)",
            params![item_id, body],
        )?;
        Self::refresh_conflict_index_tx(&tx, item_id)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn delete_pending(&self, item_id: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM pending WHERE item_id = ?1", params![item_id])?;
        Self::refresh_conflict_index_tx(&tx, item_id)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn pending_count(&self) -> Result<usize> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM pending", [], |row| row.get(0))?;
        Ok(count as usize)
    }

    pub(crate) fn unblocked_pending_count(&self) -> Result<usize> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM pending
             WHERE item_id NOT IN (SELECT item_id FROM blocked)",
            [],
            |row| row.get(0),
        )?;
        Ok(count as usize)
    }

    pub(crate) fn block_pending(&self, item_id: &str, reason: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO blocked(item_id, reason) VALUES(?1, ?2)",
            params![item_id, reason],
        )?;
        Ok(())
    }

    pub(crate) fn clear_blocked(&self, item_id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM blocked WHERE item_id = ?1", params![item_id])?;
        Ok(())
    }

    /// 尚未提交到远端的本地条目 ID（含待发与隔离项）；目录发布只用已提交内容。
    pub(crate) fn unsynced_item_ids(&self) -> Result<BTreeSet<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT item_id FROM pending UNION SELECT item_id FROM blocked")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = BTreeSet::new();
        for row in rows {
            out.insert(row?);
        }
        Ok(out)
    }

    pub(crate) fn blocked_entries(&self) -> Result<Vec<(String, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT item_id, reason FROM blocked ORDER BY item_id")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub(crate) fn blocked_count(&self) -> Result<usize> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM blocked", [], |row| row.get(0))?;
        Ok(count as usize)
    }

    pub(crate) fn list_pending(&self, limit: usize) -> Result<Vec<(String, PendingChange)>> {
        let mut stmt = self.conn.prepare(
            "SELECT item_id, body FROM pending
                 WHERE item_id NOT IN (SELECT item_id FROM blocked)
                 ORDER BY rowid LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (item_id, body) = row?;
            let pending = serde_json::from_str(&body)
                .map_err(|error| CoreError::Corrupt(format!("同步待发变更损坏：{error}")))?;
            out.push((item_id, pending));
        }
        Ok(out)
    }

    /// 全部待发条目 ID（含被隔离项；按入队顺序，不读取大载荷）。
    pub(crate) fn pending_item_ids(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT item_id FROM pending ORDER BY rowid")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// 合并上传前把一条待发 Create 从旧 ID 原子改挂到新 ID，同步迁移合并标记并清理旧 ID 状态。
    pub(crate) fn rekey_merge_import(
        &self,
        old_id: &str,
        new_id: &str,
        pending: &PendingChange,
    ) -> Result<()> {
        validate_item_id(old_id)?;
        validate_item_id(new_id)?;
        let body = encode_pending(pending)?;
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM pending WHERE item_id = ?1", params![old_id])?;
        tx.execute(
            "INSERT OR REPLACE INTO pending(item_id, body) VALUES(?1, ?2)",
            params![new_id, body],
        )?;
        for table in ["baseline", "blocked", "dirty", "conflict_index"] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE item_id = ?1"),
                params![old_id],
            )?;
        }
        tx.execute(
            "DELETE FROM meta WHERE key = ?1",
            params![format!("merge_import:{old_id}")],
        )?;
        set_meta_conn(&tx, &format!("merge_import:{new_id}"), "1")?;
        Self::refresh_conflict_index_tx(&tx, new_id)?;
        tx.commit()?;
        Ok(())
    }

    /// 本机协议 v2 清空：把本次精确条目 ID 集写入稳定清空操作（重试复用同一操作 ID）。
    pub(crate) fn queue_pending_purge(&self, item_ids: &[String]) -> Result<()> {
        if item_ids.is_empty() {
            return Ok(());
        }
        let mut ids = item_ids.to_vec();
        for id in &ids {
            validate_item_id(id)?;
            if id == LIBRARY_ITEM_ID || id == PURGE_ITEM_ID {
                return Err(CoreError::Corrupt(format!("清空条目 ID 非法：{id}")));
            }
        }
        ids.sort();
        ids.dedup();
        let (stamp, device_version) = match self.get_pending(PURGE_ITEM_ID)? {
            Some(existing) => {
                let mut merged = match existing.body {
                    ChangeBody::Purge { mut item_ids, .. } => {
                        item_ids.extend(ids);
                        item_ids.sort();
                        item_ids.dedup();
                        item_ids
                    }
                    _ => {
                        return Err(CoreError::Corrupt(
                            "清空保留 ID 上的待发变更不是 Purge".to_string(),
                        ));
                    }
                };
                merged.sort();
                merged.dedup();
                self.put_pending(
                    PURGE_ITEM_ID,
                    &PendingChange {
                        stamp: existing.stamp.clone(),
                        device_version: existing.device_version,
                        body: ChangeBody::Purge {
                            operation_id: existing.stamp.clone(),
                            item_ids: merged,
                        },
                    },
                )?;
                return Ok(());
            }
            None => self.allocate_stamp()?,
        };
        self.put_pending(
            PURGE_ITEM_ID,
            &PendingChange {
                stamp: stamp.clone(),
                device_version,
                body: ChangeBody::Purge {
                    operation_id: stamp,
                    item_ids: ids,
                },
            },
        )
    }

    /// 本地删除部分失败时把未实际清空的 ID 从待发清空集合中移除，保持精确集合。
    pub(crate) fn remove_purge_ids_from_pending(&self, item_ids: &[String]) -> Result<()> {
        if item_ids.is_empty() {
            return Ok(());
        }
        let Some(existing) = self.get_pending(PURGE_ITEM_ID)? else {
            return Ok(());
        };
        let ChangeBody::Purge {
            item_ids: mut existing_ids,
            ..
        } = existing.body
        else {
            return Err(CoreError::Corrupt(
                "清空保留 ID 上的待发变更不是 Purge".to_string(),
            ));
        };
        let removed: BTreeSet<&str> = item_ids.iter().map(String::as_str).collect();
        existing_ids.retain(|id| !removed.contains(id.as_str()));
        if existing_ids.is_empty() {
            self.delete_pending(PURGE_ITEM_ID)?;
            return Ok(());
        }
        self.put_pending(
            PURGE_ITEM_ID,
            &PendingChange {
                stamp: existing.stamp.clone(),
                device_version: existing.device_version,
                body: ChangeBody::Purge {
                    operation_id: existing.stamp,
                    item_ids: existing_ids,
                },
            },
        )
    }

    pub(crate) fn get_cursor(&self, device_id: &str) -> Result<u64> {
        let seq: Option<i64> = self
            .conn
            .query_row(
                "SELECT seq FROM cursors WHERE device_id = ?1",
                params![device_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(seq.unwrap_or(0).max(0) as u64)
    }

    pub(crate) fn set_cursor(&self, device_id: &str, seq: u64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO cursors(device_id, seq) VALUES(?1, ?2)
             ON CONFLICT(device_id) DO UPDATE SET seq = excluded.seq",
            params![device_id, seq as i64],
        )?;
        Ok(())
    }

    pub(crate) fn mark_dirty(&self, item_id: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO dirty(item_id) VALUES(?1)",
            params![item_id],
        )?;
        Ok(())
    }

    pub(crate) fn dirty_ids(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT item_id FROM dirty ORDER BY item_id")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub(crate) fn clear_dirty(&self, item_id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM dirty WHERE item_id = ?1", params![item_id])?;
        Ok(())
    }

    pub(crate) fn library_config_baseline(&self) -> Result<Option<LibraryConfig>> {
        self.get_meta(LIBRARY_CONFIG_BASE)?
            .map(|raw| {
                let mut config: LibraryConfig = serde_json::from_str(&raw)
                    .map_err(|error| CoreError::Corrupt(format!("图库配置基线损坏：{error}")))?;
                config.normalize_tag_lists();
                Ok(config)
            })
            .transpose()
    }

    /// 当前 inflight 批次包含的变更条数（供 app 面向状态/探测统计未上传工作）。
    pub(crate) fn inflight_change_count(&self) -> Result<usize> {
        Ok(self
            .get_inflight()?
            .map(|inflight| inflight.batch.changes.len())
            .unwrap_or(0))
    }

    pub(crate) fn inflight_library_archived(&self, stamp: &str) -> Result<bool> {
        Ok(self.get_meta(INFLIGHT_LIBRARY_ARCHIVED)?.as_deref() == Some(stamp))
    }

    /// 已证实发布的混合批次先归档配置，整批仍由推送完成目录发布。
    pub(crate) fn archive_inflight_library(
        &self,
        stamp: &str,
        baseline: &str,
        pending: Option<&PendingChange>,
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        set_meta_conn(&tx, LIBRARY_CONFIG_BASE, baseline)?;
        set_meta_conn(&tx, INFLIGHT_LIBRARY_ARCHIVED, stamp)?;
        Self::replace_pending_tx(&tx, LIBRARY_ITEM_ID, pending)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn get_inflight(&self) -> Result<Option<InflightRestored>> {
        let row: Option<(i64, String)> = self
            .conn
            .query_row("SELECT seq, batch FROM inflight WHERE id = 1", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let Some((seq, batch_json)) = row else {
            return Ok(None);
        };
        let seq = seq.max(0) as u64;
        let batch: RemoteBatch = serde_json::from_str(&batch_json)
            .map_err(|error| CoreError::Corrupt(format!("同步进行中批次损坏：{error}")))?;
        Ok(Some(InflightRestored { seq, batch }))
    }

    pub(crate) fn create_inflight(
        &self,
        seq: u64,
        batch: &RemoteBatch,
        snapshots: &[(&str, &[u8])],
    ) -> Result<()> {
        let batch_json = serde_json::to_string(batch)
            .map_err(|error| CoreError::Corrupt(format!("批次序列化失败：{error}")))?;
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM inflight_progress", [])?;
        tx.execute("DELETE FROM inflight_attachments", [])?;
        tx.execute("DELETE FROM inflight", [])?;
        // 进行中批次已持有完整变更快照，移除对应待发行以免长期保留双份副本。
        // 冲突候选索引随基线/待发维护；批次快照本身仍保留待发时的冲突可见性，
        // 在 finish_push 或复制恢复 rebind 时再按最新基线/待发统一刷新。
        for change in &batch.changes {
            tx.execute(
                "DELETE FROM pending WHERE item_id = ?1",
                params![change.item_id],
            )?;
        }
        tx.execute(
            "INSERT INTO inflight(id, seq, batch) VALUES(1, ?1, ?2)",
            params![seq as i64, batch_json],
        )?;
        Self::insert_inflight_attachments(&tx, snapshots)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn inflight_attachment(&self, sha256: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row(
                "SELECT payload FROM inflight_attachments WHERE sha256 = ?1",
                [sha256],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub(crate) fn remember_inflight_attachments(&self, snapshots: &[(&str, &[u8])]) -> Result<()> {
        if snapshots.is_empty() {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        Self::insert_inflight_attachments(&tx, snapshots)?;
        tx.commit()?;
        Ok(())
    }

    fn insert_inflight_attachments(conn: &Connection, snapshots: &[(&str, &[u8])]) -> Result<()> {
        let mut stmt = conn.prepare(
            "INSERT INTO inflight_attachments(sha256, payload) VALUES(?1, ?2)",
        )?;
        for (sha256, payload) in snapshots {
            stmt.execute(params![sha256, payload])?;
        }
        Ok(())
    }

    /// 只写一条附件进度行，不重写整个批次。
    pub(crate) fn mark_inflight_uploaded(&self, sha256: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO inflight_progress(sha256) VALUES(?1)",
            params![sha256],
        )?;
        Ok(())
    }

    /// 发布成功后一次性归档：更新基线、待发、元信息、清进行中批次、推进批次序号与本机游标。
    pub(crate) fn finish_push(
        &self,
        seq: u64,
        baselines: &[(String, BaselineItem)],
        pending_updates: &[(String, Option<PendingChange>)],
        meta_updates: &[(&str, &str)],
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        Self::put_baselines_tx(&tx, baselines)?;
        for (item_id, pending) in pending_updates {
            Self::replace_pending_tx(&tx, item_id, pending.as_ref())?;
        }
        for (key, value) in meta_updates {
            set_meta_conn(&tx, key, value)?;
        }
        let mut affected = BTreeSet::new();
        for (item_id, _) in baselines {
            affected.insert(item_id.as_str());
        }
        for (item_id, _) in pending_updates {
            affected.insert(item_id.as_str());
        }
        for item_id in affected {
            Self::refresh_conflict_index_tx(&tx, item_id)?;
        }
        tx.execute("DELETE FROM inflight_progress", [])?;
        tx.execute("DELETE FROM inflight_attachments", [])?;
        tx.execute("DELETE FROM inflight", [])?;
        tx.execute("DELETE FROM meta WHERE key = ?1", [INFLIGHT_LIBRARY_ARCHIVED])?;
        set_meta_conn(&tx, "next_batch_seq", &seq.saturating_add(1).to_string())?;
        tx.execute(
            "INSERT INTO cursors(device_id, seq) VALUES(?1, ?2)
             ON CONFLICT(device_id) DO UPDATE SET seq = excluded.seq",
            params![self.device_id, seq as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn replace_pending_tx(
        tx: &rusqlite::Transaction<'_>,
        item_id: &str,
        pending: Option<&PendingChange>,
    ) -> Result<()> {
        tx.execute("DELETE FROM pending WHERE item_id = ?1", [item_id])?;
        if let Some(pending) = pending {
            let body = encode_pending(pending)?;
            tx.execute(
                "INSERT OR REPLACE INTO pending(item_id, body) VALUES(?1, ?2)",
                params![item_id, body],
            )?;
        }
        Ok(())
    }

    /// 本机永久删除只记在已启用的本地同步库，不构造远端删除变更。
    /// 本机永久删除只记在已启用的本地同步库，不构造远端删除变更。
    pub(crate) fn mark_local_purge(&self, item_id: &str) -> Result<()> {
        validate_item_id(item_id)?;
        self.set_meta(&format!("local_purge:{item_id}"), "1")
    }

    /// 记录本机清空开始及其规范目录所在时间；与意图标记同事务落盘，
    /// 供崩溃重启后核对文件与索引是否确实都已清空。
    pub(crate) fn mark_local_purge_at(&self, item_id: &str, added_at: i64) -> Result<()> {
        validate_item_id(item_id)?;
        let tx = self.conn.unchecked_transaction()?;
        set_meta_conn(&tx, &format!("local_purge:{item_id}"), "1")?;
        set_meta_conn(
            &tx,
            &format!("local_purge_added_at:{item_id}"),
            &added_at.to_string(),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// 读取清空开始登记的规范目录时间；旧状态没有该键时返回 None。
    pub(crate) fn local_purge_added_at(&self, item_id: &str) -> Result<Option<i64>> {
        let Some(value) = self.get_meta(&format!("local_purge_added_at:{item_id}"))? else {
            return Ok(None);
        };
        match value.parse::<i64>() {
            Ok(added_at) => Ok(Some(added_at)),
            Err(_) => Ok(None),
        }
    }

    pub(super) fn acknowledge_local_purge(
        &self,
        item_id: &str,
        device_id: &str,
        head: Option<PurgedRecoveryHead>,
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        set_meta_conn(&tx, &format!("local_purge:{item_id}"), "1")?;
        if let Some(head) = head {
            let key = purged_recovery_head_key(item_id, device_id);
            if read_purged_recovery_head(&tx, &key)?.is_none_or(|current| current.seq <= head.seq) {
                let raw = serde_json::to_string(&head)
                    .map_err(|error| CoreError::Corrupt(format!("同步恢复基线序列化失败：{error}")))?;
                set_meta_conn(&tx, &key, &raw)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// 仅用于本机缺少条目目录的情况。旧版没有本机标记，只接受已知删除基线
    /// 或同一已同步条目的待发/进行中删除，普通缺行继续等待前置。
    pub(super) fn is_locally_purged(&self, item_id: &str) -> Result<bool> {
        if self.get_meta(&format!("local_purge:{item_id}"))?.is_some() {
            return Ok(true);
        }
        let Some(baseline) = self.get_baseline(item_id)? else {
            return Ok(false);
        };
        if baseline.deleted_at.is_some() {
            return Ok(true);
        }
        let is_delete = |body: &ChangeBody| match body {
            ChangeBody::Update { fields, .. } =>
                fields.deleted_at.as_ref().is_some_and(|field| field.value.is_some()),
            ChangeBody::Create { item, .. } => item.get("deleted_at").is_some_and(|value| !value.is_null()),
            ChangeBody::Library { .. } | ChangeBody::Purge { .. } => false,
        };
        let has_delete = self.get_pending(item_id)?.is_some_and(|pending| is_delete(&pending.body))
            || self.get_inflight()?.is_some_and(|inflight| {
                inflight.batch.changes.iter().any(|change| change.item_id == item_id && is_delete(&change.body))
            });
        Ok(has_delete)
    }

    pub(crate) fn put_baseline(&self, item_id: &str, baseline: &BaselineItem) -> Result<()> {
        let body = serde_json::to_string(baseline)
            .map_err(|error| CoreError::Corrupt(format!("同步基线序列化失败：{error}")))?;
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO baseline(item_id, body) VALUES(?1, ?2)",
            params![item_id, body],
        )?;
        Self::refresh_conflict_index_tx(&tx, item_id)?;
        tx.commit()?;
        Ok(())
    }

    /// 仅维护单个条目的冲突候选索引；随对应基线/待发事务一起提交。
    fn refresh_conflict_index_tx(tx: &rusqlite::Transaction<'_>, item_id: &str) -> Result<()> {
        let baseline_body: Option<String> = tx
            .query_row(
                "SELECT body FROM baseline WHERE item_id = ?1",
                params![item_id],
                |row| row.get(0),
            )
            .optional()?;
        let baseline = baseline_body
            .map(|body| {
                serde_json::from_str::<BaselineItem>(&body).map_err(|error| {
                    CoreError::Corrupt(format!("同步基线损坏（{item_id}）：{error}"))
                })
            })
            .transpose()?;
        let pending_body: Option<String> = tx
            .query_row(
                "SELECT body FROM pending WHERE item_id = ?1",
                params![item_id],
                |row| row.get(0),
            )
            .optional()?;
        let pending = pending_body
            .map(|body| {
                serde_json::from_str::<PendingChange>(&body).map_err(|error| {
                    CoreError::Corrupt(format!("同步待发变更损坏（{item_id}）：{error}"))
                })
            })
            .transpose()?;

        let pending_title = match pending.as_ref().map(|pending| &pending.body) {
            Some(ChangeBody::Update { fields, .. }) => fields.title.as_ref().and_then(|change| {
                let originals = change
                    .value
                    .conflict
                    .clone()
                    .filter(|parts| !parts.is_empty())?;
                Some((change.value.text.clone(), originals))
            }),
            _ => None,
        };
        let baseline_title = baseline.as_ref().and_then(|baseline| {
            let originals = baseline
                .title_conflict
                .clone()
                .filter(|parts| !parts.is_empty())?;
            Some((baseline.title.clone(), originals))
        });
        if pending_title.is_none() && baseline_title.is_none() {
            tx.execute(
                "DELETE FROM conflict_index WHERE item_id = ?1 AND kind = 'title'",
                params![item_id],
            )?;
        } else {
            let pending_title_text = pending_title.as_ref().map(|(text, _)| text.as_str());
            let pending_originals = serde_json::to_string(
                &pending_title
                    .as_ref()
                    .map(|(_, originals)| originals)
                    .cloned()
                    .unwrap_or_default(),
            )
            .map_err(|error| CoreError::Corrupt(format!("冲突原稿序列化失败：{error}")))?;
            let baseline_title_text = baseline_title.as_ref().map(|(text, _)| text.as_str());
            let baseline_originals = serde_json::to_string(
                &baseline_title
                    .as_ref()
                    .map(|(_, originals)| originals)
                    .cloned()
                    .unwrap_or_default(),
            )
            .map_err(|error| CoreError::Corrupt(format!("冲突原稿序列化失败：{error}")))?;
            tx.execute(
                "INSERT INTO conflict_index(item_id, kind, path, pending_title, pending_originals, baseline_title, baseline_originals)
                 VALUES(?1, 'title', '', ?2, ?3, ?4, ?5)
                 ON CONFLICT(item_id, kind, path) DO UPDATE SET
                    pending_title = excluded.pending_title,
                    pending_originals = excluded.pending_originals,
                    baseline_title = excluded.baseline_title,
                    baseline_originals = excluded.baseline_originals",
                params![
                    item_id,
                    pending_title_text,
                    pending_originals,
                    baseline_title_text,
                    baseline_originals
                ],
            )?;
        }

        tx.execute(
            "DELETE FROM conflict_index WHERE item_id = ?1 AND kind = 'attachment'",
            params![item_id],
        )?;
        let mut conflict_paths = BTreeSet::new();
        let mut collect = |path: &str| {
            if conflict_attachment_candidate(path) {
                conflict_paths.insert(path.to_string());
            }
        };
        if let Some(baseline) = &baseline {
            for attachment in &baseline.attachments {
                collect(&attachment.path);
            }
        }
        match pending.as_ref().map(|pending| &pending.body) {
            Some(ChangeBody::Create { attachments, .. })
            | Some(ChangeBody::Update { attachments, .. }) => {
                for attachment in attachments {
                    collect(&attachment.path);
                }
            }
            _ => {}
        }
        for path in conflict_paths {
            tx.execute(
                "INSERT INTO conflict_index(item_id, kind, path, pending_title, pending_originals, baseline_title, baseline_originals)
                 VALUES(?1, 'attachment', ?2, NULL, '[]', NULL, '[]')",
                params![item_id, path],
            )?;
        }
        Ok(())
    }

    fn rebuild_conflict_index_tx(tx: &rusqlite::Transaction<'_>) -> Result<()> {
        tx.execute("DELETE FROM conflict_index", [])?;
        let item_ids: Vec<String> = {
            let mut stmt =
                tx.prepare("SELECT item_id FROM baseline UNION SELECT item_id FROM pending")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        for item_id in item_ids {
            Self::refresh_conflict_index_tx(tx, &item_id)?;
        }
        set_meta_conn(tx, CONFLICT_INDEX_VERSION_KEY, CONFLICT_INDEX_VERSION)?;
        Ok(())
    }

    fn rebuild_conflict_index(conn: &Connection) -> Result<()> {
        let tx = conn.unchecked_transaction()?;
        Self::rebuild_conflict_index_tx(&tx)?;
        tx.commit()?;
        Ok(())
    }
}

fn conflict_index_ready(conn: &Connection) -> Result<bool> {
    let has_table: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'conflict_index')",
        [],
        |row| row.get(0),
    )?;
    Ok(has_table
        && get_meta_conn(conn, CONFLICT_INDEX_VERSION_KEY)?.as_deref()
            == Some(CONFLICT_INDEX_VERSION))
}

fn conflict_attachment_candidate(path: &str) -> bool {
    if validate_attachment_path(path).is_err() {
        return false;
    }
    path.rsplit('/')
        .next()
        .is_some_and(|name| name.starts_with("conflict-"))
}

fn conflict_state_error(error: rusqlite::Error) -> CoreError {
    CoreError::Io(std::io::Error::other(format!(
        "读取本地同步状态失败：{error}"
    )))
}

fn decode_conflict_originals(raw: &str, item_id: &str) -> Result<Vec<String>> {
    serde_json::from_str::<Vec<String>>(raw).map_err(|error| {
        CoreError::Corrupt(format!("本地同步冲突索引损坏（{item_id}）：{error}"))
    })
}

fn query_conflict_candidates(conn: &Connection, library_id: &str) -> Result<ConflictCandidates> {
    let bound: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key='library_id'", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(conflict_state_error)?;
    if bound.as_deref() != Some(library_id) {
        return Err(CoreError::Corrupt(
            "本地同步状态绑定的图库与当前图库不一致".to_string(),
        ));
    }
    let mut titles = Vec::new();
    let mut attachments = Vec::new();
    let mut stmt = conn
        .prepare(
            "SELECT item_id, kind, path, pending_title, pending_originals,
                    baseline_title, baseline_originals
             FROM conflict_index
             ORDER BY item_id, kind, path",
        )
        .map_err(conflict_state_error)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, String>(6)?,
            ))
        })
        .map_err(conflict_state_error)?;
    for row in rows {
        let (
            item_id,
            kind,
            path,
            pending_title,
            pending_originals,
            baseline_title,
            baseline_originals,
        ) = row.map_err(conflict_state_error)?;
        match kind.as_str() {
            "title" => {
                let pending_originals = decode_conflict_originals(&pending_originals, &item_id)?;
                let baseline_originals = decode_conflict_originals(&baseline_originals, &item_id)?;
                titles.push(TitleConflictCandidate {
                    item_id,
                    pending_title: (!pending_originals.is_empty())
                        .then_some(pending_title)
                        .flatten(),
                    pending_originals,
                    baseline_title: (!baseline_originals.is_empty())
                        .then_some(baseline_title)
                        .flatten(),
                    baseline_originals,
                });
            }
            "attachment" => attachments.push(AttachmentConflictCandidate {
                item_id,
                relative_path: path,
            }),
            _ => {}
        }
    }
    Ok(ConflictCandidates {
        titles,
        attachments,
    })
}

/// 读取冲突候选索引；旧状态库首次查询/打开时按基线/待发重建一次，此后只读索引。
pub(crate) fn read_conflict_candidates(
    meta_dir: &Path,
    library_id: &str,
) -> Result<ConflictCandidates> {
    let path = SyncStore::db_path(meta_dir);
    if !path.is_file() {
        return Ok(ConflictCandidates::default());
    }
    if let Ok(conn) = Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) {
        let _ = conn.busy_timeout(Duration::from_secs(5));
        if conflict_index_ready(&conn)? {
            return query_conflict_candidates(&conn, library_id);
        }
    }
    let conn = Connection::open(&path).map_err(conflict_state_error)?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(conflict_state_error)?;
    let bound: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key='library_id'", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(conflict_state_error)?;
    if bound.as_deref() != Some(library_id) {
        return Err(CoreError::Corrupt(
            "本地同步状态绑定的图库与当前图库不一致".to_string(),
        ));
    }
    SyncStore::init_schema(&conn)?;
    SyncStore::rebuild_conflict_index(&conn)?;
    query_conflict_candidates(&conn, library_id)
}

/// 从状态库恢复的进行中批次。
pub(crate) struct InflightRestored {
    pub seq: u64,
    pub batch: RemoteBatch,
}

fn encode_pending(pending: &PendingChange) -> Result<String> {
    serde_json::to_string(pending)
        .map_err(|error| CoreError::Corrupt(format!("同步待发变更序列化失败：{error}")))
}

fn install_binding(install_id: &str) -> String {
    let material = format!("fullfold-sync-install\0{install_id}");
    hex_lower(&Sha256::digest(material.as_bytes()))
}

/// 图库实例路径与本机安装标识共同决定写设备绑定；两者任一变化都必须换新设备。
fn device_binding(meta_dir: &Path, install_id: &str) -> String {
    let root = meta_dir
        .parent()
        .and_then(|path| fs::canonicalize(path).ok())
        .unwrap_or_else(|| {
            meta_dir
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| meta_dir.to_path_buf())
        });
    let material = format!(
        "fullfold-sync-device\0{install_id}\0{}",
        root.to_string_lossy()
    );
    hex_lower(&Sha256::digest(material.as_bytes()))
}

fn get_meta_conn(conn: &Connection, key: &str) -> Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM meta WHERE key = ?1",
        params![key],
        |row| row.get(0),
    )
    .optional()
    .map_err(CoreError::from)
}

fn set_meta_conn(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES(?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

/// 扫描条目目录内全部附件并计算哈希（仅在首次记录创建/恢复创建时执行）。
pub(crate) fn collect_attachments(item_dir: &Path) -> Result<Vec<AttachmentRef>> {
    let mut attachments = Vec::new();
    // 条目显式引用的本地视频原件（普通视频、实况伴生视频）一律不进入自动附件。
    let referenced_videos: std::collections::BTreeSet<String> = read_item_json(item_dir)
        .map(|item| {
            let mut paths = std::collections::BTreeSet::new();
            if let Some(rel) = item.video_file.as_deref() {
                paths.insert(rel.trim_start_matches("./").to_string());
            }
            if let Some(rel) = item.live_photo_video.as_deref() {
                paths.insert(rel.trim_start_matches("./").to_string());
            }
            for video in &item.videos {
                if let Some(rel) = video.file.as_deref() {
                    paths.insert(rel.trim_start_matches("./").to_string());
                }
            }
            paths
        })
        .unwrap_or_default();
    for entry in WalkDir::new(item_dir)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
    {
        let entry = entry.map_err(|error| {
            CoreError::Io(std::io::Error::other(format!("扫描条目文件失败：{error}")))
        })?;
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(item_dir) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        if rel.is_empty()
            || rel == "item.json"
            || crate::sync_manifest::is_excluded_path(&rel)
            || rel.split('/').any(|part| part.starts_with('.'))
            || rel.starts_with("versions/")
            || referenced_videos.contains(&rel)
        {
            continue;
        }
        // 视频原件按需下载，不随元数据/正文全量上传。
        let lower = rel.to_ascii_lowercase();
        let is_video = lower
            .rsplit_once('.')
            .is_some_and(|(_, ext)| crate::quiet_gallery::is_video_ext(ext));
        if is_video {
            continue;
        }
        validate_attachment_path(&rel)?;
        let (bytes, sha256) = sha256_file(entry.path())?;
        validate_sha256(&sha256)?;
        attachments.push(AttachmentRef {
            path: rel,
            sha256,
            bytes,
        });
    }
    attachments.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(attachments)
}

/// 去除设备本地字段后的 `item.json` 快照。
pub(crate) fn snapshot_item(item: &ItemJson) -> Result<serde_json::Value> {
    let mut copy = item.clone();
    copy.source_path = None;
    copy.quiet_doc = None;
    copy.video_file = None;
    copy.live_photo_video = None;
    copy.videos = sanitize_videos_for_sync(&copy.videos);
    serde_json::to_value(&copy)
        .map_err(|error| CoreError::Corrupt(format!("条目快照序列化失败：{error}")))
}

/// 同步载荷中的视频元数据只保留内容身份与来源；本机下载路径/已下载字节数不外投。
fn sanitize_videos_for_sync(videos: &[crate::api::ItemVideo]) -> Vec<crate::api::ItemVideo> {
    videos
        .iter()
        .cloned()
        .map(|mut video| {
            video.file = None;
            video.bytes = 0;
            video
        })
        .collect()
}

/// 用本机已下载状态补回远端视频元数据，避免远端更新把本地已有视频文件丢掉。
fn merge_local_video_state(
    local: &[crate::api::ItemVideo],
    remote: &[crate::api::ItemVideo],
) -> Vec<crate::api::ItemVideo> {
    sanitize_videos_for_sync(remote)
        .into_iter()
        .map(|mut video| {
            let matched = local.iter().find(|entry| entry.id == video.id).or_else(|| {
                video.source_key.as_deref().and_then(|key| {
                    local
                        .iter()
                        .find(|entry| entry.source_key.as_deref() == Some(key))
                })
            });
            if let Some(local_video) = matched {
                video.file = local_video.file.clone();
                video.bytes = local_video.bytes;
            }
            video
        })
        .collect()
}

/// 提取允许增量同步的字段值（规范化后用于比较与发送）。
pub(crate) fn synced_field_value(item: &ItemJson, key: &str) -> Result<serde_json::Value> {
    let value = match key {
        "note" => serde_json::Value::String(item.note.clone()),
        "rating" => serde_json::Value::from(item.rating),
        "read" => serde_json::Value::Bool(item.read),
        "read_progress" => serde_json::to_value(item.read_progress)
            .map_err(|error| CoreError::Corrupt(format!("阅读进度序列化失败：{error}")))?,
        "favorite" => serde_json::Value::Bool(item.favorite),
        "status" => serde_json::Value::String(item.status.as_json().to_string()),
        "folders" => {
            let mut folders = item.folders.clone();
            folders.sort();
            folders.dedup();
            serde_json::to_value(folders)
                .map_err(|error| CoreError::Corrupt(format!("文件夹归属序列化失败：{error}")))?
        }
        "highlights" => serde_json::to_value(&item.highlights)
            .map_err(|error| CoreError::Corrupt(format!("高亮序列化失败：{error}")))?,
        "image_notes" => serde_json::to_value(&item.image_notes)
            .map_err(|error| CoreError::Corrupt(format!("图片标注序列化失败：{error}")))?,
        "video_notes" => serde_json::to_value(&item.video_notes)
            .map_err(|error| CoreError::Corrupt(format!("视频笔记序列化失败：{error}")))?,
        "inline_images" => serde_json::to_value(&item.inline_images)
            .map_err(|error| CoreError::Corrupt(format!("正文配图清单序列化失败：{error}")))?,
        "cover" => serde_json::to_value(&item.cover)
            .map_err(|error| CoreError::Corrupt(format!("封面序列化失败：{error}")))?,
        "cover_derived" => serde_json::Value::Bool(item.cover_derived),
        "image_widths" => serde_json::to_value(&item.image_widths)
            .map_err(|error| CoreError::Corrupt(format!("图片宽度序列化失败：{error}")))?,
        "site_icon" => serde_json::to_value(&item.site_icon)
            .map_err(|error| CoreError::Corrupt(format!("站点图标序列化失败：{error}")))?,
        "author_avatar" => serde_json::to_value(&item.author_avatar)
            .map_err(|error| CoreError::Corrupt(format!("作者头像序列化失败：{error}")))?,
        "bytes" => serde_json::Value::from(item.bytes),
        "sha256" => serde_json::Value::String(item.sha256.clone()),
        "reading_min" => serde_json::Value::from(item.reading_min),
        "excerpt" => serde_json::to_value(&item.excerpt)
            .map_err(|error| CoreError::Corrupt(format!("摘要序列化失败：{error}")))?,
        "author" => serde_json::to_value(&item.author)
            .map_err(|error| CoreError::Corrupt(format!("作者序列化失败：{error}")))?,
        "published_at" => serde_json::to_value(&item.published_at)
            .map_err(|error| CoreError::Corrupt(format!("发布时间序列化失败：{error}")))?,
        "source_url" => serde_json::to_value(&item.source_url)
            .map_err(|error| CoreError::Corrupt(format!("来源链接序列化失败：{error}")))?,
        "failed_images" => serde_json::to_value(&item.failed_images)
            .map_err(|error| CoreError::Corrupt(format!("失败图片列表序列化失败：{error}")))?,
        "failed_images_dismissed" => serde_json::Value::Bool(item.failed_images_dismissed),
        "template" => serde_json::to_value(&item.template)
            .map_err(|error| CoreError::Corrupt(format!("模板序列化失败：{error}")))?,
        "chat" => serde_json::to_value(&item.chat)
            .map_err(|error| CoreError::Corrupt(format!("对话归档序列化失败：{error}")))?,
        "duration_ms" => serde_json::Value::from(item.duration_ms),
        "platform" => serde_json::to_value(&item.platform)
            .map_err(|error| CoreError::Corrupt(format!("平台序列化失败：{error}")))?,
        "media_url" => serde_json::to_value(&item.media_url)
            .map_err(|error| CoreError::Corrupt(format!("媒体直链序列化失败：{error}")))?,
        "expected_bytes" => serde_json::to_value(item.expected_bytes)
            .map_err(|error| CoreError::Corrupt(format!("预计大小序列化失败：{error}")))?,
        "videos" => serde_json::to_value(sanitize_videos_for_sync(&item.videos))
            .map_err(|error| CoreError::Corrupt(format!("视频列表序列化失败：{error}")))?,
        "is_live_photo" => serde_json::Value::Bool(item.is_live_photo),
        _ => return Err(CoreError::Corrupt(format!("不支持的同步字段：{key}"))),
    };
    canonical_synced_field(key, value)
}

fn canonical_typed<T>(
    value: serde_json::Value,
    bad: impl Fn(serde_json::Error) -> CoreError,
) -> Result<serde_json::Value>
where
    T: serde::Serialize + serde::de::DeserializeOwned,
{
    let parsed: T = serde_json::from_value(value).map_err(&bad)?;
    serde_json::to_value(parsed).map_err(bad)
}

pub(crate) fn canonical_synced_field(
    key: &str,
    value: serde_json::Value,
) -> Result<serde_json::Value> {
    let bad = |error: serde_json::Error| {
        CoreError::Corrupt(format!("同步字段 {key} 无法规范化：{error}"))
    };
    match key {
        "note" => Ok(serde_json::Value::String(
            serde_json::from_value::<String>(value).map_err(bad)?,
        )),
        "rating" => Ok(serde_json::Value::from(
            serde_json::from_value::<u8>(value).map_err(bad)?,
        )),
        "read" | "favorite" => Ok(serde_json::Value::Bool(
            serde_json::from_value::<bool>(value).map_err(bad)?,
        )),
        "read_progress" => {
            let progress = serde_json::from_value::<f32>(value).map_err(bad)?;
            serde_json::to_value(progress).map_err(bad)
        }
        "status" => {
            let status = serde_json::from_value::<String>(value).map_err(bad)?;
            if !matches!(status.as_str(), "inbox" | "filed" | "archived") {
                return Err(CoreError::Corrupt("状态值未知".to_string()));
            }
            Ok(serde_json::Value::String(status))
        }
        "folders" => {
            let mut folders = serde_json::from_value::<Vec<String>>(value).map_err(bad)?;
            folders.sort();
            folders.dedup();
            serde_json::to_value(folders).map_err(bad)
        }
        "highlights" => {
            let items = serde_json::from_value::<Vec<Highlight>>(value).map_err(bad)?;
            serde_json::to_value(items).map_err(bad)
        }
        "image_notes" => {
            let items = serde_json::from_value::<Vec<ImageNote>>(value).map_err(bad)?;
            serde_json::to_value(items).map_err(bad)
        }
        "video_notes" => {
            let items = serde_json::from_value::<Vec<VideoNote>>(value).map_err(bad)?;
            serde_json::to_value(items).map_err(bad)
        }
        "inline_images" => canonical_typed::<Vec<ItemInlineImage>>(value, bad),
        "cover" | "site_icon" | "author_avatar" | "excerpt" | "author" | "published_at"
        | "source_url" | "platform" | "media_url" => canonical_typed::<Option<String>>(value, bad),
        "cover_derived" | "failed_images_dismissed" | "is_live_photo" => {
            canonical_typed::<bool>(value, bad)
        }
        "image_widths" => canonical_typed::<BTreeMap<String, u8>>(value, bad),
        "bytes" | "duration_ms" => canonical_typed::<u64>(value, bad),
        "reading_min" => canonical_typed::<u32>(value, bad),
        "sha256" => canonical_typed::<String>(value, bad),
        "failed_images" => canonical_typed::<Vec<String>>(value, bad),
        "template" => canonical_typed::<Option<crate::template::ClipTemplate>>(value, bad),
        "chat" => canonical_typed::<Option<crate::chat::ChatArchive>>(value, bad),
        "expected_bytes" => canonical_typed::<Option<u64>>(value, bad),
        "videos" => {
            let videos = serde_json::from_value::<Vec<crate::api::ItemVideo>>(value)
                .map(|videos| sanitize_videos_for_sync(&videos))
                .map_err(bad)?;
            serde_json::to_value(videos).map_err(bad)
        }
        _ => Err(CoreError::Corrupt(format!("不支持的同步字段：{key}"))),
    }
}

/// 把同步字段写入条目；只动该字段，不触碰设备本地字段或未识别字段。
pub(crate) fn apply_synced_field(
    item: &mut ItemJson,
    key: &str,
    value: &serde_json::Value,
) -> Result<()> {
    let canonical = canonical_synced_field(key, value.clone())?;
    let bad =
        |error: serde_json::Error| CoreError::Corrupt(format!("同步字段 {key} 解析失败：{error}"));
    match key {
        "note" => item.note = serde_json::from_value(canonical).map_err(bad)?,
        "rating" => item.rating = serde_json::from_value(canonical).map_err(bad)?,
        "read" => item.read = serde_json::from_value(canonical).map_err(bad)?,
        "read_progress" => item.read_progress = serde_json::from_value(canonical).map_err(bad)?,
        "favorite" => item.favorite = serde_json::from_value(canonical).map_err(bad)?,
        "status" => {
            let status: String = serde_json::from_value(canonical).map_err(bad)?;
            item.status = ItemStatus::from_json(Some(status.as_str()));
        }
        "folders" => item.folders = serde_json::from_value(canonical).map_err(bad)?,
        "highlights" => item.highlights = serde_json::from_value(canonical).map_err(bad)?,
        "image_notes" => item.image_notes = serde_json::from_value(canonical).map_err(bad)?,
        "video_notes" => item.video_notes = serde_json::from_value(canonical).map_err(bad)?,
        "inline_images" => item.inline_images = serde_json::from_value(canonical).map_err(bad)?,
        "cover" => item.cover = serde_json::from_value(canonical).map_err(bad)?,
        "cover_derived" => item.cover_derived = serde_json::from_value(canonical).map_err(bad)?,
        "image_widths" => item.image_widths = serde_json::from_value(canonical).map_err(bad)?,
        "site_icon" => item.site_icon = serde_json::from_value(canonical).map_err(bad)?,
        "author_avatar" => item.author_avatar = serde_json::from_value(canonical).map_err(bad)?,
        "bytes" => item.bytes = serde_json::from_value(canonical).map_err(bad)?,
        "sha256" => item.sha256 = serde_json::from_value(canonical).map_err(bad)?,
        "reading_min" => item.reading_min = serde_json::from_value(canonical).map_err(bad)?,
        "excerpt" => item.excerpt = serde_json::from_value(canonical).map_err(bad)?,
        "author" => item.author = serde_json::from_value(canonical).map_err(bad)?,
        "published_at" => item.published_at = serde_json::from_value(canonical).map_err(bad)?,
        "source_url" => item.source_url = serde_json::from_value(canonical).map_err(bad)?,
        "failed_images" => item.failed_images = serde_json::from_value(canonical).map_err(bad)?,
        "failed_images_dismissed" => {
            item.failed_images_dismissed = serde_json::from_value(canonical).map_err(bad)?;
        }
        "template" => item.template = serde_json::from_value(canonical).map_err(bad)?,
        "chat" => item.chat = serde_json::from_value(canonical).map_err(bad)?,
        "duration_ms" => item.duration_ms = serde_json::from_value(canonical).map_err(bad)?,
        "platform" => item.platform = serde_json::from_value(canonical).map_err(bad)?,
        "media_url" => item.media_url = serde_json::from_value(canonical).map_err(bad)?,
        "expected_bytes" => item.expected_bytes = serde_json::from_value(canonical).map_err(bad)?,
        "videos" => {
            let remote: Vec<crate::api::ItemVideo> =
                serde_json::from_value(canonical).map_err(bad)?;
            item.videos = merge_local_video_state(&item.videos, &remote);
        }
        "is_live_photo" => item.is_live_photo = serde_json::from_value(canonical).map_err(bad)?,
        _ => return Err(CoreError::Corrupt(format!("不支持的同步字段：{key}"))),
    }
    Ok(())
}

/// 计算相对基线新增或内容变化的附件（本地清理删除不进入差量）。
pub(crate) fn changed_attachments(
    scanned: &[AttachmentRef],
    baseline: &[AttachmentRef],
) -> Vec<AttachmentRef> {
    let known: BTreeMap<&str, &AttachmentRef> = baseline
        .iter()
        .map(|attachment| (attachment.path.as_str(), attachment))
        .collect();
    scanned
        .iter()
        .filter(|attachment| {
            known
                .get(attachment.path.as_str())
                .is_none_or(|old| old.sha256 != attachment.sha256 || old.bytes != attachment.bytes)
        })
        .cloned()
        .collect()
}

/// 把远端新增/替换的附件合并进基线清单（按路径覆盖，不删除旧路径）。
pub(crate) fn merge_baseline_attachments(
    baseline: &mut Vec<AttachmentRef>,
    incoming: &[AttachmentRef],
) {
    for attachment in incoming {
        if let Some(existing) = baseline
            .iter_mut()
            .find(|item| item.path == attachment.path)
        {
            *existing = attachment.clone();
        } else {
            baseline.push(attachment.clone());
        }
    }
    baseline.sort_by(|a, b| a.path.cmp(&b.path));
}

/// 按“本地当前值 vs 基线”重算某条目的待发变更。
///
/// 只读写该条目的基线/待发行；常规元数据编辑不扫描条目文件，附件变更由显式扫描入口
/// 传入 `scanned_attachments` 并只记录新增/替换项。
pub(crate) fn recompute_pending(
    store: &SyncStore,
    item: &ItemJson,
    item_dir: &Path,
    scanned_attachments: Option<Vec<AttachmentRef>>,
    title_override: Option<&TitleValue>,
) -> Result<()> {
    recompute_pending_inner(
        store,
        item,
        item_dir,
        scanned_attachments,
        title_override,
        false,
    )
}

/// 应用远端更新后重算待发：保留拉取前已落盘的离线稿同版原件引用，
/// 不能被本轮远端覆盖后的基线替换，否则对端清空后会把他人正文当成本机原稿。
pub(crate) fn recompute_pending_after_remote(
    store: &SyncStore,
    item: &ItemJson,
    item_dir: &Path,
    scanned_attachments: Option<Vec<AttachmentRef>>,
    title_override: Option<&TitleValue>,
) -> Result<()> {
    recompute_pending_inner(
        store,
        item,
        item_dir,
        scanned_attachments,
        title_override,
        true,
    )
}

fn recompute_pending_inner(
    store: &SyncStore,
    item: &ItemJson,
    item_dir: &Path,
    scanned_attachments: Option<Vec<AttachmentRef>>,
    title_override: Option<&TitleValue>,
    preserve_existing_recovery: bool,
) -> Result<()> {
    let id = &item.id;
    let existing = store.get_pending(id)?;
    let preserved_recovery = if preserve_existing_recovery {
        match existing.as_ref().map(|pending| &pending.body) {
            Some(ChangeBody::Update { base, .. }) => base.recovery_attachments.clone(),
            _ => None,
        }
    } else {
        None
    };
    let baseline = store.get_baseline(id)?;

    if baseline.is_none() {
        let attachments = match scanned_attachments {
            Some(attachments) => attachments,
            None => match existing.as_ref().map(|pending| &pending.body) {
                Some(ChangeBody::Create { attachments, .. }) => attachments.clone(),
                _ => collect_attachments(item_dir)?,
            },
        };
        let body = ChangeBody::Create {
            item: snapshot_item(item)?,
            attachments,
        };
        let (stamp, device_version) = match existing {
            Some(existing) => (existing.stamp, existing.device_version),
            None => store.allocate_stamp()?,
        };
        store.put_pending(
            id,
            &PendingChange {
                stamp,
                device_version,
                body,
            },
        )?;
        return Ok(());
    }

    let baseline = baseline.unwrap_or_default();
    let tags = normalize_tags(&item.tags);
    let mut fields = ChangeFields::default();
    if item.title != baseline.title {
        let title_value = match title_override {
            Some(value) if value.text == item.title => value.clone(),
            _ => match existing.as_ref().map(|pending| &pending.body) {
                Some(ChangeBody::Update { fields, .. }) => match &fields.title {
                    Some(change) if change.value.text == item.title => change.value.clone(),
                    _ => TitleValue::plain(item.title.clone()),
                },
                _ => TitleValue::plain(item.title.clone()),
            },
        };
        fields.title = Some(FieldChange {
            value: title_value,
            base_version: baseline.title_version.clone(),
        });
    }
    if tags != baseline.tags {
        fields.tags = Some(FieldChange {
            value: tags,
            base_version: baseline.tags_version.clone(),
        });
    }
    if item.deleted_at != baseline.deleted_at {
        fields.deleted_at = Some(FieldChange {
            value: item.deleted_at.clone(),
            base_version: baseline.deleted_version.clone(),
        });
    }
    for key in SYNCED_FIELDS {
        let local = synced_field_value(item, key)?;
        if baseline.fields.get(*key) != Some(&local) {
            fields.extra.insert(
                (*key).to_string(),
                FieldChange {
                    value: local,
                    base_version: baseline.field_versions.get(*key).cloned(),
                },
            );
        }
    }
    let scanned_for_recovery = scanned_attachments.clone();
    let attachments = match scanned_attachments {
        Some(scanned) => changed_attachments(&scanned, &baseline.attachments),
        None => match existing.as_ref().map(|pending| &pending.body) {
            Some(ChangeBody::Update { attachments, .. }) => attachments.clone(),
            _ => Vec::new(),
        },
    };
    if fields.is_empty() && attachments.is_empty() {
        store.delete_pending(id)?;
        store.clear_blocked(id)?;
        return Ok(());
    }
    let (stamp, device_version) = match existing {
        Some(existing) => (existing.stamp, existing.device_version),
        None => store.allocate_stamp()?,
    };
    let mut attachment_base = BTreeMap::new();
    for attachment in &attachments {
        if let Some(known) = baseline
            .attachments
            .iter()
            .find(|entry| entry.path == attachment.path)
        {
            attachment_base.insert(attachment.path.clone(), known.sha256.clone());
        }
    }
    let recovery = if let Some(mut preserved) = preserved_recovery {
        // 拉取只重算差量；离线稿里未被本次远端修改覆盖的原件仍保留旧版本。
        merge_baseline_attachments(&mut preserved, &attachments);
        (!preserved.is_empty()).then_some(preserved)
    } else if let Some(scanned) = scanned_for_recovery {
        (!scanned.is_empty()).then_some(scanned)
    } else {
        let mut full = baseline.attachments.clone();
        merge_baseline_attachments(&mut full, &attachments);
        (!full.is_empty()).then_some(full)
    };
    let base = ChangeBase {
        title_version: baseline.title_version.clone(),
        tags_version: baseline.tags_version.clone(),
        deleted_version: baseline.deleted_version.clone(),
        fields: baseline.field_versions.clone(),
        attachments: attachment_base,
        recovery_attachments: recovery,
    };
    store.put_pending(
        id,
        &PendingChange {
            stamp,
            device_version,
            body: ChangeBody::Update {
                fields,
                base,
                attachments,
            },
        },
    )
}

/// 推送完成归档时：以新基线重算某条目的待发差量（保留传输期间产生的本地编辑）。
///
/// 与 [`recompute_pending`] 的已有基线分支一致，但不会先改写基线表，供
/// [`SyncStore::finish_push`] 在单个事务里原子写入基线与待发。
pub(crate) fn pending_update_against_baseline(
    store: &SyncStore,
    item: &ItemJson,
    baseline: &BaselineItem,
    scanned_attachments: Option<Vec<AttachmentRef>>,
) -> Result<Option<PendingChange>> {
    let existing = store.get_pending(&item.id)?;
    let tags = normalize_tags(&item.tags);
    let mut fields = ChangeFields::default();
    if item.title != baseline.title {
        let title_value = match existing.as_ref().map(|pending| &pending.body) {
            Some(ChangeBody::Update { fields, .. }) => match &fields.title {
                Some(change) if change.value.text == item.title => change.value.clone(),
                _ => TitleValue::plain(item.title.clone()),
            },
            _ => TitleValue::plain(item.title.clone()),
        };
        fields.title = Some(FieldChange {
            value: title_value,
            base_version: baseline.title_version.clone(),
        });
    }
    if tags != baseline.tags {
        fields.tags = Some(FieldChange {
            value: tags,
            base_version: baseline.tags_version.clone(),
        });
    }
    if item.deleted_at != baseline.deleted_at {
        fields.deleted_at = Some(FieldChange {
            value: item.deleted_at.clone(),
            base_version: baseline.deleted_version.clone(),
        });
    }
    for key in SYNCED_FIELDS {
        let local = synced_field_value(item, key)?;
        if baseline.fields.get(*key) != Some(&local) {
            fields.extra.insert(
                (*key).to_string(),
                FieldChange {
                    value: local,
                    base_version: baseline.field_versions.get(*key).cloned(),
                },
            );
        }
    }
    let attachments = match scanned_attachments {
        Some(scanned) => changed_attachments(&scanned, &baseline.attachments),
        None => match existing.as_ref().map(|pending| &pending.body) {
            Some(ChangeBody::Update { attachments, .. }) => attachments.clone(),
            _ => Vec::new(),
        },
    };
    if fields.is_empty() && attachments.is_empty() {
        return Ok(None);
    }
    let (stamp, device_version) = match existing {
        Some(existing) => (existing.stamp, existing.device_version),
        None => store.allocate_stamp()?,
    };
    let mut attachment_base = BTreeMap::new();
    for attachment in &attachments {
        if let Some(known) = baseline
            .attachments
            .iter()
            .find(|entry| entry.path == attachment.path)
        {
            attachment_base.insert(attachment.path.clone(), known.sha256.clone());
        }
    }
    let mut recovery = baseline.attachments.clone();
    merge_baseline_attachments(&mut recovery, &attachments);
    let base = ChangeBase {
        title_version: baseline.title_version.clone(),
        tags_version: baseline.tags_version.clone(),
        deleted_version: baseline.deleted_version.clone(),
        fields: baseline.field_versions.clone(),
        attachments: attachment_base,
        recovery_attachments: (!recovery.is_empty()).then_some(recovery),
    };
    Ok(Some(PendingChange {
        stamp,
        device_version,
        body: ChangeBody::Update {
            fields,
            base,
            attachments,
        },
    }))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_scan_skips_video_originals_versions_and_derived_caches() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("item");
        fs::create_dir_all(dir.join("files").join("inline")).unwrap();
        fs::create_dir_all(dir.join("versions")).unwrap();
        fs::create_dir_all(dir.join(".fullfold").join("cache")).unwrap();
        fs::write(dir.join("item.json"), b"{}").unwrap();
        fs::write(dir.join("files").join("content.md"), b"body").unwrap();
        fs::write(dir.join("files").join("inline").join("a.png"), b"png").unwrap();
        fs::write(dir.join("files").join("clip.mp4"), b"video-original").unwrap();
        fs::write(dir.join("versions").join("old.md"), b"local backup").unwrap();
        fs::write(dir.join("files").join("keep.txt"), b"keep").unwrap();
        let attachments = collect_attachments(&dir).unwrap();
        let paths: Vec<&str> = attachments.iter().map(|att| att.path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["files/content.md", "files/inline/a.png", "files/keep.txt"]
        );
    }
}
