//! `Backend` 实现：图库打开/重建、导入、检索、编辑、回收站、缩略图。

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard};
use std::time::{Duration, UNIX_EPOCH};

use image::ImageFormat;
use sha2::{Digest, Sha256};
use url::Url;

use crate::api::{
    CacheUsage, CloudSyncAction, CloudSyncConflict, CloudSyncConflictKind, CloudSyncDirectoryState,
    CloudSyncLibraryList, CloudSyncLocalSummary, CloudSyncMergePreview, CloudSyncMergeProgress, CloudSyncMergeResult,
    CloudSyncPendingItem, CloudSyncPendingKind, CloudSyncPendingList, CloudSyncPendingState,
    CloudSyncProgress, CloudSyncProvider, CloudSyncStatus, CloudSyncSummary, CloudSyncTarget,
    CloudSyncTargetInspection, DiskSpaceReport, SafeCleanOutcome, VideoReleaseOutcome,
    VideoReleaseTarget, AnnotationHit, ArticleDoc, ArticleReading, ArticleSnapshot, Backend,
    CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureReport, CoreError,
    QuarantineReason,
    Counts, DeleteOutcome, Exif, Filter, ItemOpOutcome, Folder, FolderHit, FolderId, ImportProgress, ImportReport, ImportSource, Item,
    ItemId, ItemKind, ItemStatus, ItemVideo, LibraryInfo, Page, Patch, QuietApplyOutcome,
    QuietDoc, QuietExport, QuietLinkedItem, QuietMarkdownExport, QuietNoteReport,
    QuietVersion, Result, ScopeFilter, SearchGroups, Sort, TagCount,
    normalize_folder_color, normalize_tag_color, normalize_tag_name,
};
use crate::sync::{PushObserver, RemoteLibrary, SYNC_PROTOCOL, SYNC_PROTOCOL_LATEST, SyncStorage};
use crate::sync::s3::{S3Config, S3Storage};
use crate::sync::webdav::WebDavStorage;
use crate::icon_style::{IconSpec, normalize_icon_spec, sanitize_icon_spec};
use crate::article;
use crate::capture;
use crate::index::{self, Index, IndexedRow};
use crate::library_txn::{
    LibraryTxn, check_folder_field, check_tag_membership, folder_on_disk, folder_subtree_for_delete,
};
use crate::meta;
use crate::model::{
    FolderRecord, ItemJson, LibraryJson, PendingFolderCleanup, canonical_dir, read_item_json,
    read_item_json_with_audit, read_library,
    set_deleted_at, write_item_json,
};
use crate::palette;
use crate::render;
use crate::staging::{self, StagedItem};
use crate::thumb;
use crate::util::{
    atomic_write, hex_lower, item_dir, meta_dir,
    ms_to_rfc3339, mtime_ms, new_id, normalize_tags, now_ms,
};

mod adopt_image;
mod clip_images;
mod export;
mod migration;

pub(crate) struct WriteTxn<'a> {
    disk: LibraryTxn<'a>,
    _local: MutexGuard<'a, ()>,
}

const ARTICLE_PUBLIC_CACHE_CAP: usize = 32;

#[derive(Default)]
struct ArticlePublicCache {
    text: HashMap<ItemId, CachedPublicText>,
    text_order: VecDeque<ItemId>,
    snapshots: HashMap<ItemId, CachedPublicSnapshot>,
    snapshot_order: VecDeque<ItemId>,
}

struct CachedPublicText {
    raw_hash: [u8; 32],
    metadata_reason: Option<QuarantineReason>,
    markdown: Option<String>,
    quarantine: Option<QuarantineReason>,
}

struct CachedPublicSnapshot {
    raw_hash: [u8; 32],
    metadata_reason: Option<QuarantineReason>,
    safe: bool,
    quarantine: Option<QuarantineReason>,
}

fn remember_cached<K: Eq + std::hash::Hash + Clone, V>(
    map: &mut HashMap<K, V>,
    order: &mut VecDeque<K>,
    key: K,
    value: V,
) {
    if map.insert(key.clone(), value).is_some() {
        if let Some(pos) = order.iter().position(|item| item == &key) {
            order.remove(pos);
        }
    } else if order.len() >= ARTICLE_PUBLIC_CACHE_CAP
        && let Some(oldest) = order.pop_front()
    {
        map.remove(&oldest);
    }
    order.push_back(key);
}

/// Fullfold 核心库实例。
pub struct Fullfold {
    root: PathBuf,
    meta_dir: PathBuf,
    library_path: PathBuf,
    read_only: bool,
    library_id: RwLock<String>,
    library: RwLock<LibraryJson>,
    index: Mutex<Index>,
    write_lock: Mutex<()>,
    /// 主动重试 unreadable 文章时的有界轮转游标 `(added_at, id)`；刷新/换库归零。
    unreadable_retry_cursor: Mutex<Option<(i64, String)>>,
    /// 公开投影结果的内存缓存：按当前内容哈希 + 元数据审计结果校验，不缓存原文/未校验快照。
    article_public_cache: Mutex<ArticlePublicCache>,
    /// 调用方显式传入的本机同步安装标识；普通未启用同步的图库不解析也不创建配置。
    sync_install_id: Option<String>,
}

const PURGE_RESIDUE_DIR: &str = "purge-residue";

fn purge_path_exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

impl Fullfold {
    /// 成功清空条目在物理清理前暂存的同卷隔离目录；只存放已经从用户可见位置
    /// 原子移出的条目残料，不属于回收站/索引，也不会被图库扫描发现。
    pub(crate) fn purge_residue_dir(&self) -> PathBuf {
        self.meta_dir.join(PURGE_RESIDUE_DIR)
    }

    /// 将唯一可见的条目目录原子改名到隔离残料目录。改名失败（例如 Windows
    /// 文件被占用）时不改动索引与原目录，条目保持完整可见并可重试。
    pub(crate) fn commit_visible_purge_to_residue(
        &self,
        item_id: &str,
        canonical: &Path,
        trashed: &Path,
    ) -> Result<PathBuf> {
        let has_canonical = purge_path_exists(canonical)?;
        let has_trashed = purge_path_exists(trashed)?;
        let source = match (has_canonical, has_trashed) {
            (true, false) => canonical,
            (false, true) => trashed,
            (true, true) => {
                return Err(CoreError::Corrupt(format!(
                    "清空目标同时存在规范目录与回收站目录，已保留原条目：{item_id}"
                )));
            }
            (false, false) => {
                return Err(CoreError::Corrupt(format!(
                    "清空目标目录不存在，已保留索引记录待核对：{item_id}"
                )));
            }
        };
        let meta = fs::symlink_metadata(source)?;
        if !meta.file_type().is_dir() {
            return Err(CoreError::Corrupt(format!(
                "清空目标不是普通目录，已保留原条目：{}",
                source.display()
            )));
        }
        let root = self.purge_residue_dir();
        match fs::symlink_metadata(&root) {
            Ok(meta) if meta.file_type().is_dir() => {}
            Ok(_) => {
                return Err(CoreError::Corrupt(
                    "清空隔离目录不是普通目录，已保留原条目".to_string(),
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&root)?;
            }
            Err(error) => return Err(error.into()),
        }
        let residue = root.join(item_id);
        if purge_path_exists(&residue)? {
            return Err(CoreError::Corrupt(format!(
                "清空隔离残料已存在，已保留原条目：{item_id}"
            )));
        }
        fs::rename(source, &residue)?;
        Ok(residue)
    }

    fn purge_locked(&self, ids: &[ItemId]) -> Result<DeleteOutcome> {
        let was_dirty = self.mark_dirty()?;
        let trash = self.meta_dir.join("trash");
        let sync_store = crate::sync::enabled(self)
            .then(|| crate::sync::open_existing_store(self, &self.info().id))
            .transpose();
        let mut outcome = DeleteOutcome::default();
        let sync_store = match sync_store {
            Ok(store) => store,
            Err(error) => {
                outcome.failed = ids.len();
                outcome.error = Some(format!(
                    "无法记录同步清空状态：{error}，已保留回收站内容，请重试"
                ));
                if let Err(e) = self.finish_mutation(was_dirty) {
                    if outcome.error.is_none() {
                        outcome.error = Some(e.to_string());
                    }
                }
                return Ok(outcome);
            }
        };
        let db = self.db()?;
        let mut candidates = Vec::new();
        if let Some(store) = &sync_store {
            for id in ids {
                if let Some(row) = db.row(id)?
                    && row.deleted_at.is_some()
                {
                    candidates.push(id.clone());
                }
            }
            if !candidates.is_empty() {
                if let Err(error) = store.queue_pending_purge(&candidates) {
                    outcome.failed = candidates.len();
                    outcome.error = Some(format!(
                        "无法记录云同步清空操作：{error}，已保留回收站内容，请重试"
                    ));
                    drop(db);
                    if let Err(e) = self.finish_mutation(was_dirty) {
                        if outcome.error.is_none() {
                            outcome.error = Some(e.to_string());
                        }
                    }
                    return Ok(outcome);
                }
            }
        }
        for id in ids {
            let mut cleared = false;
            let result = (|| -> Result<bool> {
                let Some(row) = db.row(id)? else { return Ok(false) };
                if row.deleted_at.is_none() {
                    return Ok(false);
                }
                let canonical = item_dir(&self.root, row.added_at, id);
                let trashed = trash.join(id);
                // 先记录本机清空意图与规范目录时间；只有实际缺文件的条目才按清空处理。
                if let Some(store) = &sync_store {
                    store.mark_local_purge_at(id, row.added_at)?;
                }
                // 原子改名是用户可见清空的提交点；任何后续崩溃都不会留下半截 trash 条目。
                let residue = self.commit_visible_purge_to_residue(id, &canonical, &trashed)?;
                cleared = true;
                db.delete(id)?;
                if let Some(store) = &sync_store {
                    store.delete_pending(id)?;
                    store.clear_blocked(id)?;
                    store.clear_dirty(id)?;
                }
                // 物理删除只针对已经离开可见位置的隔离残料；中断可由重启/推送前清理重试。
                let _ = fs::remove_dir_all(&residue);
                Ok(true)
            })();
            match result {
                Ok(true) => outcome.deleted.push(id.clone()),
                Ok(false) => {}
                Err(e) => {
                    if cleared {
                        // 文件与索引已真正清空，后续同步状态清理失败交重启/推送前对账补齐；
                        // 不能把它当未删除项误从待发清空集合移除。
                        outcome.deleted.push(id.clone());
                    } else {
                        outcome.failed += 1;
                    }
                    if outcome.error.is_none() {
                        outcome.error = Some(e.to_string());
                    }
                }
            }
        }
        drop(db);
        if !candidates.is_empty() {
            let deleted: std::collections::BTreeSet<&str> =
                outcome.deleted.iter().map(String::as_str).collect();
            let failed: Vec<String> = candidates
                .into_iter()
                .filter(|id| !deleted.contains(id.as_str()))
                .collect();
            if !failed.is_empty() {
                if let Some(store) = &sync_store {
                    if let Err(error) = store.remove_purge_ids_from_pending(&failed) {
                        if outcome.error.is_none() {
                            outcome.error = Some(format!("无法更新云同步清空集合：{error}"));
                        }
                    }
                }
            }
        }
        if let Err(e) = self.finish_mutation(was_dirty) {
            if outcome.error.is_none() {
                outcome.error = Some(e.to_string());
            }
        }
        self.cleanup_purge_residues();
        Ok(outcome)
    }


    /// 打开库；库不存在时以该文件夹为根新建。
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        Self::open_named(root, None)
    }

    /// 打开库；仅新建时使用 `name`。
    pub fn open_named(root: impl AsRef<Path>, name: Option<&str>) -> Result<Self> {
        Self::open_impl(root.as_ref(), name, false, None)
    }

    /// 打开库并显式绑定本机同步安装标识（不依赖硬件指纹，也不写入图库外配置）。
    ///
    /// 适合嵌入式调用方或测试显式提供独立安装身份；未启用同步时不会落盘任何同步配置。
    pub fn open_with_sync_install_id(
        root: impl AsRef<Path>,
        install_id: impl Into<String>,
    ) -> Result<Self> {
        Self::open_impl(root.as_ref(), None, false, Some(install_id.into()))
    }

    /// 只读打开已有图库。跳过迁移与暂存回收，必要时在内存中重建索引。
    pub fn open_read_only(root: impl AsRef<Path>) -> Result<Self> {
        Self::open_impl(root.as_ref(), None, true, None)
    }

    fn open_impl(
        root: &Path,
        name: Option<&str>,
        read_only: bool,
        sync_install_id: Option<String>,
    ) -> Result<Self> {
        let root = root.to_path_buf();
        let meta = meta_dir(&root);
        let library_path = meta.join("library.json");
        let index_path = meta.join("index.db");
        let (library, index, txn, existed, recovered_recapture) = if read_only {
            let library = read_library(&library_path)?;
            let index = match Index::open_current_read_only(&index_path, &root) {
                Ok(Some(index)) => index,
                Err(error @ CoreError::Unsupported(_)) => return Err(error),
                _ => {
                    let mut index = Index::in_memory()?;
                    Self::rebuild_open_index(&root, &mut index)?;
                    index
                }
            };
            (library, index, None, true, false)
        } else {
            fs::create_dir_all(&meta)?;
            let (library, txn) = LibraryTxn::open_existing_or_initialize(&library_path, &root, name)?;
            let (index, existed) = Index::open(&index_path, &root)?;
            fs::create_dir_all(meta.join("cache").join("thumbs"))?;
            fs::create_dir_all(meta.join("trash"))?;
            staging::recover(&meta)?;
            let recovered_recapture = crate::recapture::recover_interrupted_recapture(&root)?;
            (library, index, Some(txn), existed, recovered_recapture)
        };

        let backend = Self {
            root,
            meta_dir: meta,
            library_path: library_path.clone(),
            read_only,
            library_id: RwLock::new(library.id.clone()),
            library: RwLock::new(library),
            index: Mutex::new(index),
            write_lock: Mutex::new(()),
            unreadable_retry_cursor: Mutex::new(None),
            article_public_cache: Mutex::new(ArticlePublicCache::default()),
            sync_install_id,
        };
        if let Some(txn) = txn {
            let mut index = backend.db()?;
            if recovered_recapture
                || !existed
                || index.is_dirty()?
                || !index.item_schema_is_verified(&backend.root)?
            {
                Self::rebuild_open_index(&backend.root, &mut index)?;
            }
            drop(index);
            // 单个条目暂不可写时保留待清理记录，下次维护打开可继续。
            backend.complete_folder_cleanup(
                &txn, backend.disk_library(&txn)?.pending_folder_cleanup,
            )?;
            // 旧版拆分的「静态图 + 伴生 MOV」两条素材自动合并为一条实况。
            // 迁移只是打开图库时的自愈优化：任何失败都不能让整个图库打不开，
            // 保留原数据并告警；若可能已发生部分变更则重建索引反映磁盘真相。
            let candidates = backend.db()?.live_photo_candidates()?;
            let migrated = match crate::live_photo::migrate_split_live_photos(
                &backend.root,
                &candidates,
            ) {
                Ok(migrated) => migrated,
                Err(error) => {
                    eprintln!(
                        "[live-photo] 旧版实况迁移失败，已保留原数据并跳过：{error}"
                    );
                    1
                }
            };
            if migrated > 0 {
                Self::rebuild_open_index(&backend.root, &mut *backend.db()?)?;
            }
            backend.recover_video_downloads();
        }
        // 同步状态损坏绝不能拖垮本地图库打开；真实同步操作仍会明确报错。
        if !read_only
            && crate::sync::enabled(&backend)
            && let Ok(_sync_guard) = backend.write_guard()
        {
            match crate::sync::recover_dirty(&backend) {
                Ok(()) => {
                    let library_id = backend.info().id;
                    if let Ok(store) =
                        crate::sync::open_existing_store(&backend, &library_id)
                        && let Err(error) = backend.reconcile_pending_purge(&store)
                    {
                        eprintln!(
                            "[sync] 同步清空对账失败（本地图库仍可正常打开）：{error}"
                        );
                    }
                }
                Err(error) => {
                    eprintln!("[sync] 同步状态恢复失败（本地图库仍可正常打开）：{error}");
                }
            }
        }
        if !read_only {
            backend.cleanup_purge_residues();
        }
        Ok(backend)
    }

    fn rebuild_open_index(root: &Path, index: &mut Index) -> Result<()> {
        let scanned = index::scan(root);
        ensure_no_future_item_schema(root, scanned.failed)?;
        index.rebuild(&scanned, true, &mut |_, _, _| {})?;
        Ok(())
    }

    /// 当前图库身份 ID 的只读副本（加入远端后可能变化）。
    pub(crate) fn library_id(&self) -> String {
        self.library_id
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// 调用方显式传入的同步安装标识（若有）。
    pub(crate) fn sync_install_id_override(&self) -> Option<&str> {
        self.sync_install_id.as_deref()
    }

    /// 库根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 元数据目录（`.fullfold/`）；video 模块的暂存目录也在这里。
    pub(crate) fn meta_path(&self) -> &Path {
        &self.meta_dir
    }

    pub(crate) fn db(&self) -> Result<MutexGuard<'_, Index>> {
        self.index
            .lock()
            .map_err(|_| CoreError::Locked("索引锁被污染".to_string()))
    }

    pub(crate) fn ensure_writable(&self) -> Result<()> {
        if self.read_only {
            return Err(CoreError::Unsupported("图库以只读模式打开".to_string()));
        }
        Ok(())
    }

    // 实例写锁 → index.db-library.lock → 已有的 library.lock → library / index。
    pub(crate) fn write_guard(&self) -> Result<WriteTxn<'_>> {
        self.ensure_writable()?;
        let local = self.write_lock
            .lock()
            .map_err(|_| CoreError::Locked("写锁被污染".to_string()))?;
        let disk = LibraryTxn::begin(&self.library_path)?;
        self.db()?.ensure_item_schema_supported()?;
        Ok(WriteTxn { disk, _local: local })
    }

    fn lib(&self) -> Result<RwLockReadGuard<'_, LibraryJson>> {
        self.library
            .read()
            .map_err(|_| CoreError::Locked("库元数据锁被污染".to_string()))
    }

    fn update_library<T>(
        &self,
        txn: &LibraryTxn<'_>,
        edit: impl FnOnce(&LibraryJson, &mut LibraryJson) -> Result<T>,
    ) -> Result<T> {
        let mut seen = self.library
            .write()
            .map_err(|_| CoreError::Locked("库元数据锁被污染".to_string()))?;
        txn.update(&mut seen, edit)
    }

    fn disk_library(&self, txn: &LibraryTxn<'_>) -> Result<LibraryJson> {
        let seen = self.lib()?;
        txn.read(&seen)
    }

    fn complete_folder_cleanup(
        &self,
        txn: &LibraryTxn<'_>,
        pending: impl IntoIterator<Item = (FolderId, PendingFolderCleanup)>,
    ) -> Result<Option<CoreError>> {
        let mut first_error = None;
        for (id, cleanup) in pending {
            let was_dirty = self.mark_dirty()?;
            let mut remaining = Vec::new();
            for (item_id, added_at) in cleanup.items {
                if let Err(error) = self.clear_item_folder_refs(&item_id, added_at, &cleanup.folders) {
                    first_error.get_or_insert(error);
                    remaining.push((item_id, added_at));
                }
            }
            if remaining.is_empty() {
                self.db()?.remove_folder_assignments(&cleanup.folders)?;
            }
            self.update_library(txn, |_, next| {
                if remaining.is_empty() {
                    next.pending_folder_cleanup.remove(&id);
                } else {
                    next.pending_folder_cleanup.insert(id, PendingFolderCleanup {
                        folders: cleanup.folders,
                        items: remaining,
                    });
                }
                Ok(())
            })?;
            self.finish_mutation(was_dirty)?;
        }
        Ok(first_error)
    }

    fn clear_item_folder_refs(&self, id: &str, added_at: i64, folders: &[FolderId]) -> Result<()> {
        if !id.starts_with("cap_") || Path::new(id).file_name().and_then(|name| name.to_str()) != Some(id) {
            return Err(CoreError::Corrupt(format!("待清理条目 ID 无效：{id}")));
        }
        let canonical = item_dir(&self.root, added_at, id);
        let trash = self.meta_dir.join("trash").join(id);
        let (dir, trashed) = if canonical.join("item.json").try_exists()? {
            (canonical, false)
        } else if trash.join("item.json").try_exists()? {
            (trash, true)
        } else if canonical.try_exists()? || trash.try_exists()? {
            return Err(CoreError::NotFound(format!("待清理条目 {id} 缺少 item.json")));
        } else {
            return self.db()?.delete(id);
        };
        let mut item = read_item_json(&dir)?;
        let before = item.folders.len();
        item.folders.retain(|folder| !folders.contains(folder));
        let changed = before != item.folders.len();
        if changed {
            crate::sync::mark_dirty_id(self, id)?;
            write_item_json(&dir, &item)?;
        }
        {
            let db = self.db()?;
            if db.row(id)?.is_some() {
                db.update_fields(&item, trashed)?;
            } else {
                db.upsert_recovered_item(&item, &dir, trashed)?;
            }
        }
        if changed {
            crate::sync::record_updated(self, &dir)?;
        }
        Ok(())
    }

    pub(crate) fn locate(&self, id: &str) -> Result<Located> {
        let row = self
            .db()?
            .row(id)?
            .ok_or_else(|| CoreError::NotFound(format!("条目 {id}")))?;
        let canonical = item_dir(&self.root, row.added_at, id);
        if canonical.join("item.json").is_file() {
            return Ok(Located {
                dir: canonical,
                trashed: row.deleted_at.is_some(),
                row,
            });
        }
        let trash_dir = self.meta_dir.join("trash").join(id);
        if trash_dir.join("item.json").is_file() {
            return Ok(Located {
                dir: trash_dir,
                trashed: true,
                row,
            });
        }
        Err(CoreError::NotFound(format!("条目 {id}")))
    }

    /// 读取某文章在目标语言下已缓存的块译文并合成双语 Markdown；无缓存返回原文。
    fn bilingual_article_markdown(
        &self,
        id: &ItemId,
        markdown: &str,
        target_lang: &str,
    ) -> Result<String> {
        let lang = crate::translate::normalize_target_lang(target_lang);
        let hash = crate::translate::content_hash(markdown);
        let map = self
            .db()?
            .translations_for_export(id, &hash, &lang)?;
        if map.is_empty() {
            return Ok(markdown.to_string());
        }
        let blocks = crate::translate::extract_blocks(markdown);
        Ok(crate::translate::append_bilingual_markdown(
            markdown,
            &blocks,
            &map,
            crate::translate::TranslationMode::Bilingual,
        ))
    }

    fn patch_one(&self, id: &str, patch: &Patch, library: &LibraryJson) -> Result<Item> {
        let located = self.locate(id)?;
        let mut item = read_item_json(&located.dir)?;
        apply_patch(&mut item, patch, library)?;
        crate::model::scrub_public_item_fields(&mut item);
        crate::sync::mark_dirty_id(self, id)?;
        let was_dirty = self.mark_dirty()?;
        write_item_json(&located.dir, &item)?;
        self.db()?.update_fields(&item, located.trashed)?;
        self.finish_mutation(was_dirty)?;
        crate::sync::record_updated(self, &located.dir)?;
        item.to_item()
    }

    /// 建立或清除 Quiet 关联；只有文章条目允许建立。
    fn set_quiet_doc(&self, id: &str, doc: Option<QuietDoc>) -> Result<Item> {
        let _guard = self.write_guard()?;
        let located = self.locate(id)?;
        let mut item = read_item_json(&located.dir)?;
        if doc.is_some() && item.kind != ItemKind::Article {
            return Err(CoreError::Unsupported(
                "只有文章剪藏可以关联 Quiet 文档".to_string(),
            ));
        }
        item.quiet_doc = doc
            .as_ref()
            .map(crate::model::QuietDocJson::from_api);
        let was_dirty = self.mark_dirty()?;
        write_item_json(&located.dir, &item)?;
        self.db()?.update_fields(&item, located.trashed)?;
        self.finish_mutation(was_dirty)?;
        item.to_item()
    }

    /// 只改某个条目的 Quiet 指针字段并落盘（不触碰高亮与待推队列）。
    fn update_quiet_pointer(
        &self,
        id: &str,
        mutate: impl FnOnce(&mut crate::model::QuietDocJson),
    ) -> Result<Item> {
        let _guard = self.write_guard()?;
        let located = self.locate(id)?;
        let mut item = read_item_json(&located.dir)?;
        let Some(doc) = item.quiet_doc.as_mut() else {
            return Err(CoreError::Unsupported("条目未关联 Quiet 文档".to_string()));
        };
        mutate(doc);
        let was_dirty = self.mark_dirty()?;
        write_item_json(&located.dir, &item)?;
        self.db()?.update_fields(&item, located.trashed)?;
        self.finish_mutation(was_dirty)?;
        item.to_item()
    }

    /// 改动真相源前先标记索引为「重建中」；返回此前是否已脏。
    ///
    /// 中途崩溃则下次打开自动重建；本来已脏时不擅自清掉标记。
    pub(crate) fn mark_dirty(&self) -> Result<bool> {
        let db = self.db()?;
        let was_dirty = db.is_dirty()?;
        db.set_dirty(true)?;
        Ok(was_dirty)
    }

    fn mark_clean(&self) -> Result<()> {
        self.db()?.set_dirty(false)
    }

    pub(crate) fn finish_mutation(&self, was_dirty: bool) -> Result<()> {
        if was_dirty { Ok(()) } else { self.mark_clean() }
    }

    fn folder_count(&self, id: &str) -> Result<usize> {
        let library = self.lib()?;
        Ok(self
            .db()?
            .folder_counts_for(&library, None)?
            .into_iter()
            .find(|(folder, _)| folder == id)
            .map(|(_, count)| count)
            .unwrap_or(0))
    }

    /// 过滤并去重捕获载荷里的目标文件夹 ID，并对被忽略的不存在 ID 追加明确警告。
    pub(crate) fn valid_capture_folders_with_warnings(
        &self,
        folders: &[FolderId],
        warnings: &mut Vec<String>,
    ) -> Result<Vec<FolderId>> {
        let valid = self.valid_capture_folders(folders)?;
        let requested: std::collections::HashSet<&str> =
            folders.iter().map(String::as_str).collect();
        if valid.len() < requested.len() {
            push_capture_warning(
                warnings,
                "部分所选文件夹已不存在，未应用到本次保存",
            );
        }
        Ok(valid)
    }

    /// 过滤并去重捕获载荷里的目标文件夹 ID，忽略不存在的 ID 防止破坏捕获流程。
    pub(crate) fn valid_capture_folders(&self, folders: &[FolderId]) -> Result<Vec<FolderId>> {
        if folders.is_empty() {
            return Ok(Vec::new());
        }
        let seen = self.lib()?;
        let library = read_library(&self.library_path)?;
        if library.id != seen.id || library.revision < seen.revision {
            return Err(CoreError::Locked("图库元数据冲突，请重新打开图库".to_string()));
        }
        let mut out = Vec::new();
        for id in folders {
            if library.folder(id).is_some() && !out.contains(id) {
                out.push(id.clone());
            }
        }
        Ok(out)
    }

    /// 当前图库级同步配置快照（文件夹结构、标签定义与样式）。
    pub(crate) fn current_library_config(&self) -> Result<crate::sync::LibraryConfig> {
        let library = self.lib()?;
        let folders = library
            .folders
            .iter()
            .cloned()
            .map(serde_json::to_value)
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|error| CoreError::Corrupt(format!("文件夹配置序列化失败：{error}")))?;
        let tag_styles = serde_json::to_value(&library.tag_styles)
            .map_err(|error| CoreError::Corrupt(format!("标签样式序列化失败：{error}")))?;
        let mut config = crate::sync::LibraryConfig {
            folders,
            deleted_folders: Vec::new(),
            clip_tags: library.clip_tags.clone(),
            gallery_tags: library.gallery_tags.clone(),
            tag_styles,
            tag_base: None,
        };
        config.normalize_tag_lists();
        Ok(config)
    }

    /// 空库是否没有需要同步的图库级配置。
    pub(crate) fn library_config_is_empty(&self) -> Result<bool> {
        let library = self.lib()?;
        Ok(library.folders.is_empty()
            && library.clip_tags.is_empty()
            && library.gallery_tags.is_empty()
            && library.tag_styles.is_empty())
    }

    /// 空库加入远端图库：把本地 `library.json` 的图库 ID 改为远端身份。
    pub(crate) fn adopt_sync_library_id(
        &self,
        guard: &WriteTxn<'_>,
        new_id: &str,
    ) -> Result<()> {
        self.update_library(&guard.disk, |_, next| {
            next.id = new_id.to_string();
            Ok(())
        })?;
        *self
            .library_id
            .write()
            .map_err(|_| CoreError::Locked("图库身份锁被污染".to_string()))? = new_id.to_string();
        Ok(())
    }

    /// 应用远端图库配置：合并文件夹（更新时间新者胜出）、处理显式删除并同步标签定义/样式。
    pub(crate) fn apply_synced_library_config(
        &self,
        guard: &WriteTxn<'_>,
        config: &crate::sync::LibraryConfig,
        previous: &crate::sync::LibraryConfig,
    ) -> Result<()> {
        let remote_folders: Vec<FolderRecord> = config
            .folders
            .iter()
            .cloned()
            .map(|value| {
                serde_json::from_value(value)
                    .map_err(|error| CoreError::Corrupt(format!("远端文件夹记录损坏：{error}")))
            })
            .collect::<Result<Vec<_>>>()?;
        let remote_styles: std::collections::BTreeMap<String, crate::icon_style::TagStyleRecord> =
            serde_json::from_value(config.tag_styles.clone())
                .map_err(|error| CoreError::Corrupt(format!("远端标签样式损坏：{error}")))?;
        let deleted: HashSet<String> = config.deleted_folders.iter().cloned().collect();
        self.update_library(&guard.disk, |_, next| {
            for remote in remote_folders {
                if deleted.contains(&remote.id) {
                    continue;
                }
                match next.folders.iter_mut().find(|folder| folder.id == remote.id) {
                    Some(local) => {
                        let local_ts = local.updated_at.unwrap_or(0);
                        let remote_ts = remote.updated_at.unwrap_or(0);
                        if remote_ts >= local_ts && *local != remote {
                            *local = remote;
                        }
                    }
                    None => next.folders.push(remote),
                }
            }
            let mut removed = deleted;
            loop {
                let mut grew = false;
                for folder in &next.folders {
                    if let Some(parent) = &folder.parent
                        && removed.contains(parent)
                        && removed.insert(folder.id.clone())
                    {
                        grew = true;
                    }
                }
                if !grew {
                    break;
                }
            }
            next.folders.retain(|folder| !removed.contains(&folder.id));
            // 远端已同步集合之上只重放本机相对旧基线的新增与删除。
            next.clip_tags =
                crate::sync::apply_tag_delta(&config.clip_tags, &previous.clip_tags, &next.clip_tags)?;
            next.gallery_tags = crate::sync::apply_tag_delta(
                &config.gallery_tags,
                &previous.gallery_tags,
                &next.gallery_tags,
            )?;
            for (key, remote) in remote_styles {
                let local_newer = next
                    .tag_styles
                    .get(&key)
                    .is_some_and(|local| local.updated_at.unwrap_or(0) > remote.updated_at.unwrap_or(0));
                if !local_newer {
                    next.tag_styles.insert(key, remote);
                }
            }
            Ok(())
        })
    }

    /// 恢复单条回收站条目；调用方必须已持有写锁（供 restore 与恢复同图复用）。
    pub(crate) fn restore_one_locked(&self, id: &ItemId) -> Result<bool> {
        let located = self.locate(id)?;
        if !located.trashed {
            return Ok(false);
        }
        let mut item = read_item_json(&located.dir)?;
        set_deleted_at(&mut item, None);
        let target = canonical_dir(&self.root, &item)?;
        if target != located.dir {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            if target.exists() {
                return Err(CoreError::Locked(format!(
                    "恢复目标已存在：{}",
                    target.display()
                )));
            }
        }
        self.move_trash_item_locked(&located.dir, &target, &item, write_item_json)?;
        Ok(true)
    }

    fn move_trash_item_locked(
        &self,
        source: &Path,
        target: &Path,
        item: &ItemJson,
        write_metadata: impl FnOnce(&Path, &ItemJson) -> Result<()>,
    ) -> Result<()> {
        crate::sync::mark_dirty_id(self, &item.id)?;
        // 崩溃时重扫：回收站目录中的条目即使还没有 deleted_at 也按已删除处理。
        let was_dirty = self.mark_dirty()?;
        let moved = source != target;
        if moved && let Err(error) = fs::rename(source, target) {
            self.finish_mutation(was_dirty)?;
            return Err(error.into());
        }
        if let Err(error) = write_metadata(target, item) {
            if moved && let Err(rollback) = fs::rename(target, source) {
                return Err(CoreError::Io(std::io::Error::other(format!(
                    "写入条目状态失败：{error}。回滚目录移动失败：{rollback}"
                ))));
            }
            self.finish_mutation(was_dirty)?;
            return Err(error);
        }
        crate::video::invalidate_download_token(target);
        self.db()?.upsert(item, item.deleted_at.is_some(), None)?;
        self.finish_mutation(was_dirty)?;
        crate::sync::record_updated(self, target)?;
        Ok(())
    }
}

pub(crate) struct Located {
    pub dir: PathBuf,
    pub trashed: bool,
    pub row: IndexedRow,
}

/// 扫描出现失败条目时核对是否含未来版本 `item.json`：是则拒开，普通坏条目仍跳过。
fn ensure_no_future_item_schema(root: &Path, failed: usize) -> Result<()> {
    if failed > 0
        && let Some(detail) = crate::model::future_item_schema(root)
    {
        return Err(CoreError::Unsupported(format!(
            "资料库包含更高版本的条目，请升级 Fullfold：{detail}"
        )));
    }
    Ok(())
}

fn search_tokens(text: &str) -> Vec<String> {
    text.trim()
        .to_lowercase()
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// 文件夹祖先路径（`祖父 / 父`）；防自指/环。
fn folder_parent_path(folder: &Folder, by_id: &HashMap<&str, &Folder>) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    seen.insert(folder.id.as_str());
    let mut current = folder.parent.as_deref();
    while let Some(parent_id) = current {
        if !seen.insert(parent_id) {
            break;
        }
        let Some(parent) = by_id.get(parent_id) else {
            break;
        };
        parts.push(parent.name.as_str());
        current = parent.parent.as_deref();
    }
    parts.reverse();
    parts.join(" / ")
}

impl Fullfold {
    /// 真实批注命中：扫描 `highlight_count > 0` 的条目 JSON，按引文/批注文本匹配全部查询词。
    fn collect_annotation_hits(
        &self,
        tokens: Option<&[String]>,
        scope: Option<ScopeFilter>,
        limit: usize,
    ) -> Result<(Vec<AnnotationHit>, usize)> {
        let candidates = self.db()?.annotation_candidates(scope)?;
        let mut hits: Vec<AnnotationHit> = Vec::new();
        for (id, added_at) in candidates {
            let Ok(item) = self.item(&id) else {
                continue;
            };
            if item.highlights.is_empty() {
                continue;
            }
            for hl in &item.highlights {
                let quote = hl.quote.trim();
                let note = hl.note.trim();
                if quote.is_empty() && note.is_empty() {
                    continue;
                }
                if let Some(tokens) = tokens {
                    let hay = format!("{}\n{}", quote.to_lowercase(), note.to_lowercase());
                    if !tokens.iter().all(|token| hay.contains(token)) {
                        continue;
                    }
                }
                hits.push(AnnotationHit {
                    item_id: item.id.clone(),
                    item_title: item.title.clone(),
                    item_kind: item.kind,
                    highlight_id: hl.id.clone(),
                    quote: quote.to_string(),
                    note: note.to_string(),
                    color: hl.color.clone(),
                    created_at: hl.created_at,
                    added_at,
                });
            }
        }
        hits.sort_by(|a, b| {
            b.added_at
                .cmp(&a.added_at)
                .then_with(|| b.created_at.cmp(&a.created_at))
                .then_with(|| a.item_id.cmp(&b.item_id))
                .then_with(|| a.highlight_id.cmp(&b.highlight_id))
        });
        let total = hits.len();
        hits.truncate(limit);
        Ok((hits, total))
    }

    /// 真实文件夹命中：按真实文件夹名与祖先路径匹配全部查询词。
    fn collect_folder_hits(
        &self,
        tokens: Option<&[String]>,
        scope: Option<ScopeFilter>,
        limit: usize,
    ) -> Result<(Vec<FolderHit>, usize)> {
        let scoped: Vec<(Folder, ScopeFilter)> = match scope {
            Some(s) => self
                .folders_for(Some(s))?
                .into_iter()
                .map(|folder| (folder, s))
                .collect(),
            None => {
                let mut all: Vec<(Folder, ScopeFilter)> = self
                    .folders_for(Some(ScopeFilter::Gallery))?
                    .into_iter()
                    .map(|folder| (folder, ScopeFilter::Gallery))
                    .collect();
                all.extend(
                    self.folders_for(Some(ScopeFilter::Clips))?
                        .into_iter()
                        .map(|folder| (folder, ScopeFilter::Clips)),
                );
                all
            }
        };
        let by_id: HashMap<&str, &Folder> = scoped
            .iter()
            .map(|(folder, _)| (folder.id.as_str(), folder))
            .collect();
        let mut hits: Vec<FolderHit> = Vec::new();
        for (folder, folder_scope) in &scoped {
            let path = folder_parent_path(folder, &by_id);
            if let Some(tokens) = tokens {
                let hay = if path.is_empty() {
                    folder.name.to_lowercase()
                } else {
                    format!("{path} / {}", folder.name).to_lowercase()
                };
                if !tokens.iter().all(|token| hay.contains(token)) {
                    continue;
                }
            }
            hits.push(FolderHit {
                id: folder.id.clone(),
                name: folder.name.clone(),
                path,
                item_count: folder.item_count,
                scope: *folder_scope,
            });
        }
        hits.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        let total = hits.len();
        hits.truncate(limit);
        Ok((hits, total))
    }

}


impl Fullfold {
    fn project_public_content(
        &self,
        id: &ItemId,
        item_dir: &Path,
        metadata_reason: Option<QuarantineReason>,
    ) -> Result<(Option<String>, Option<QuarantineReason>)> {
        let raw = fs::read_to_string(item_dir.join("files").join("content.md"))?;
        let raw_hash: [u8; 32] = Sha256::digest(raw.as_bytes()).into();
        let cache = self
            .article_public_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(entry) = cache.text.get(id)
            && entry.raw_hash == raw_hash
            && entry.metadata_reason == metadata_reason
        {
            return Ok((entry.markdown.clone(), entry.quarantine));
        }
        drop(cache);
        let (markdown, quarantine) = match metadata_reason {
            Some(found) => (None, Some(found)),
            None => match crate::article::project_public_text(&raw) {
                crate::article::PublicText::Safe(text) => (Some(text), None),
                crate::article::PublicText::Quarantined(found) => (None, Some(found)),
            },
        };
        let mut cache = self
            .article_public_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let ArticlePublicCache { text, text_order, .. } = &mut *cache;
        remember_cached(
            text,
            text_order,
            id.clone(),
            CachedPublicText {
                raw_hash,
                metadata_reason,
                markdown: markdown.clone(),
                quarantine,
            },
        );
        Ok((markdown, quarantine))
    }

    fn project_public_snapshot(
        &self,
        id: &ItemId,
        item_dir: &Path,
        metadata_reason: Option<QuarantineReason>,
    ) -> Result<ArticleSnapshot> {
        if let Some(found) = metadata_reason {
            return Ok(ArticleSnapshot {
                snapshot: None,
                quarantine: Some(found),
            });
        }
        let html = item_dir.join("files").join("snapshot.html");
        if !html.is_file() {
            return Ok(ArticleSnapshot {
                snapshot: None,
                quarantine: None,
            });
        }
        let raw = fs::read_to_string(&html)?;
        let raw_hash: [u8; 32] = Sha256::digest(raw.as_bytes()).into();
        let cache = self
            .article_public_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(entry) = cache.snapshots.get(id)
            && entry.raw_hash == raw_hash
            && entry.metadata_reason == metadata_reason
        {
            return Ok(ArticleSnapshot {
                snapshot: entry.safe.then_some(html),
                quarantine: entry.quarantine,
            });
        }
        drop(cache);
        let (safe, quarantine) = match crate::article::project_public_snapshot_html(&raw) {
            crate::article::PublicText::Safe(_) => (true, None),
            crate::article::PublicText::Quarantined(found) => (false, Some(found)),
        };
        let mut cache = self
            .article_public_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let ArticlePublicCache { snapshots, snapshot_order, .. } = &mut *cache;
        remember_cached(
            snapshots,
            snapshot_order,
            id.clone(),
            CachedPublicSnapshot {
                raw_hash,
                metadata_reason,
                safe,
                quarantine,
            },
        );
        Ok(ArticleSnapshot {
            snapshot: safe.then_some(html),
            quarantine,
        })
    }
}

/// 公开读取文章正文：有界投影；隔离时返回安全提示 Markdown 与原因，绝不返回原文。
fn public_article_markdown(
    item_dir: &Path,
    metadata_reason: Option<crate::article::QuarantineReason>,
) -> Result<(String, Option<crate::article::QuarantineReason>)> {
    let raw = fs::read_to_string(item_dir.join("files").join("content.md"))?;
    let mut reason = metadata_reason;
    let cleaned = match crate::article::project_public_text(&raw) {
        crate::article::PublicText::Safe(text) => text,
        crate::article::PublicText::Quarantined(found) => {
            reason.get_or_insert(found);
            String::new()
        }
    };
    if let Some(found) = reason {
        return Ok((crate::article::quarantine_notice_markdown(), Some(found)));
    }
    Ok((cleaned, None))
}

impl Backend for Fullfold {
    fn info(&self) -> LibraryInfo {
        LibraryInfo {
            root: self.root.clone(),
            id: self.library_id.read().unwrap_or_else(|error| error.into_inner()).clone(),
            name: self.library.read().unwrap_or_else(|error| error.into_inner()).name.clone(),
        }
    }

    fn item_chat(&self, id: &ItemId) -> Result<Option<crate::chat::ChatArchive>> {
        let located = self.locate(id)?;
        Ok(read_item_json(&located.dir)?.chat)
    }

    fn counts(&self) -> Result<Counts> {
        self.counts_for(None)
    }

    fn counts_for(&self, scope: Option<ScopeFilter>) -> Result<Counts> {
        self.db()?.counts_for(scope)
    }

    fn query(&self, filter: &Filter, sort: Sort, offset: usize, limit: usize) -> Result<Page> {
        let library = self.lib()?;
        let mut page = self.db()?.query(filter, sort, offset, limit, &library)?;
        // 站点图标按查询时点解析绝对路径（`files/...` 相对条目目录）；
        // 回收站条目已移到 `.fullfold/trash/<id>`，两处都找不到则回退地球图标。
        for item in &mut page.items {
            if let Some(relative) = item.site_icon.take() {
                let canonical = item_dir(&self.root, item.added_at, &item.id).join(&relative);
                let trashed = self.meta_dir.join("trash").join(&item.id).join(&relative);
                item.site_icon = if canonical.is_file() {
                    Some(canonical)
                } else if trashed.is_file() {
                    Some(trashed)
                } else {
                    None
                };
            }
        }
        Ok(page)
    }

    fn search_groups(
        &self,
        text: &str,
        scope: Option<ScopeFilter>,
        per_group: usize,
    ) -> Result<SearchGroups> {
        let per_group = per_group.max(1);
        let mut groups = self.db()?.search_groups(text, scope, per_group)?;
        for item in &mut groups.title_hits {
            if let Some(relative) = item.site_icon.take() {
                let canonical = item_dir(&self.root, item.added_at, &item.id).join(&relative);
                let trashed = self.meta_dir.join("trash").join(&item.id).join(&relative);
                item.site_icon = if canonical.is_file() {
                    Some(canonical)
                } else if trashed.is_file() {
                    Some(trashed)
                } else {
                    None
                };
            }
        }
        let tokens = search_tokens(text);
        if !tokens.is_empty() {
            let (annotations, annotation_total) =
                self.collect_annotation_hits(Some(&tokens), scope, per_group)?;
            let (folders, folder_total) =
                self.collect_folder_hits(Some(&tokens), scope, per_group)?;
            groups.annotation_hits = annotations;
            groups.annotation_total = annotation_total;
            groups.folder_hits = folders;
            groups.folder_total = folder_total;
        }
        Ok(groups)
    }

    fn all_annotations(
        &self,
        scope: Option<ScopeFilter>,
        limit: usize,
    ) -> Result<(Vec<AnnotationHit>, usize)> {
        self.collect_annotation_hits(None, scope, limit.max(1))
    }

    fn all_folders(
        &self,
        scope: Option<ScopeFilter>,
        limit: usize,
    ) -> Result<(Vec<FolderHit>, usize)> {
        self.collect_folder_hits(None, scope, limit.max(1))
    }

    fn backfill_body_step(&self, limit: usize) -> Result<usize> {
        self.db()?.backfill_body_step(limit)
    }

    fn backfill_palette_step(&self, limit: usize) -> Result<usize> {
        self.run_palette_backfill_step(limit)
    }

    fn item(&self, id: &ItemId) -> Result<Item> {
        let located = self.locate(id)?;
        let mut item = read_item_json(&located.dir)?;
        if located.trashed && item.deleted_at.is_none() {
            set_deleted_at(
                &mut item,
                Some(located.row.deleted_at.unwrap_or_else(now_ms)),
            );
        }
        item.to_item()
    }

    fn exif(&self, id: &ItemId) -> Result<Exif> {
        let located = self.locate(id)?;
        let mut exif = source_image(&located.dir)
            .map(|original| meta::read_exif(&original))
            .unwrap_or_default();
        // 图片站（如 Unsplash）下载的原图常被剥掉 EXIF：
        // 用页面里提取并随条目落盘的拍摄参数补齐文件缺失的字段。
        if let Ok(stored) = read_item_json(&located.dir)
            && let Some(page_exif) = stored.exif.as_ref().filter(|e| !e.is_empty())
        {
            let page = page_exif.to_api();
            exif.camera = exif.camera.or(page.camera);
            exif.lens = exif.lens.or(page.lens);
            exif.taken_at = exif.taken_at.or(page.taken_at);
            exif.iso = exif.iso.or(page.iso);
            exif.aperture = exif.aperture.or(page.aperture);
            exif.shutter = exif.shutter.or(page.shutter);
            exif.focal = exif.focal.or(page.focal);
        }
        Ok(exif)
    }

    fn quiet_link(&self, id: &ItemId, doc: QuietDoc) -> Result<Item> {
        self.set_quiet_doc(id, Some(doc))
    }

    fn quiet_unlink(&self, id: &ItemId) -> Result<Item> {
        self.set_quiet_doc(id, None)
    }

    fn quiet_linked(&self) -> Result<Vec<QuietLinkedItem>> {
        let rows = self.db()?.quiet_linked_rows()?;
        let mut out = Vec::new();
        for (id, _title) in rows {
            let Ok(located) = self.locate(&id) else {
                continue;
            };
            let Ok(json) = read_item_json(&located.dir) else {
                continue;
            };
            if let Some(doc) = json.quiet_doc.as_ref() {
                out.push(QuietLinkedItem {
                    id: json.id.clone(),
                    title: json.title.clone(),
                    doc: doc.to_api(),
                });
            }
        }
        Ok(out)
    }

    fn quiet_note_result(&self, id: &ItemId, report: QuietNoteReport) -> Result<()> {
        let _guard = self.write_guard()?;
        let located = self.locate(id)?;
        let mut item = read_item_json(&located.dir)?;
        let Some(doc) = item.quiet_doc.as_mut() else {
            return Err(CoreError::Unsupported("条目未关联 Quiet 文档".to_string()));
        };
        for hid in &report.synced_ids {
            if !doc.synced_note_ids.contains(hid) {
                doc.synced_note_ids.push(hid.clone());
            }
        }
        for (hid, link) in &report.comment_links {
            doc.comment_ids.insert(hid.clone(), link.clone());
        }
        for hid in &report.forget_links {
            doc.comment_ids.remove(hid);
        }
        for hid in &report.forget_synced {
            doc.synced_note_ids.retain(|id| id != hid);
        }
        doc.pending = report.pending;
        // 队列与已同步 ID / 线程映射都要有上限：坏 CLI 长期不可用时也不让 item.json 无界增长。
        if doc.pending.len() > QUIET_PENDING_MAX {
            let overflow = doc.pending.len() - QUIET_PENDING_MAX;
            doc.pending.drain(..overflow);
        }
        // 绝不盲目按当前 item.highlights 剪掉 comment_ids：连删批注或待删队列尚未推送成功时，
        // 线程映射必须保留，直到对应 Delete 执行成功并经 forget_links 显式移除。
        doc.synced_note_ids.retain(|id| {
            item.highlights.iter().any(|hl| &hl.id == id)
                || doc.pending.iter().any(|op| &op.highlight_id == id)
                || doc.comment_ids.contains_key(id)
        });
        if let Some(rev) = report.new_rev.filter(|rev| !rev.is_empty()) {
            // 推送批注也会推进 Quiet 的 rev。若正文基线之外还有未应用的远端改动，
            // 新 rev 同样带着那些改动：继续记为待应用，绝不能直接挪动 last_rev。
            if doc.pending_remote_rev.is_empty() {
                doc.last_rev = rev;
            } else {
                doc.pending_remote_rev = rev;
            }
            doc.last_synced_at = now_ms();
        }
        let was_dirty = self.mark_dirty()?;
        write_item_json(&located.dir, &item)?;
        self.db()?.update_fields(&item, located.trashed)?;
        self.finish_mutation(was_dirty)?;
        Ok(())
    }

    fn quiet_mark_remote(&self, id: &ItemId, rev: &str) -> Result<Item> {
        self.update_quiet_pointer(id, |doc| {
            doc.pending_remote_rev = rev.to_string();
        })
    }

    fn quiet_mark_synced(&self, id: &ItemId, rev: &str) -> Result<Item> {
        self.update_quiet_pointer(id, |doc| {
            if !rev.is_empty() {
                doc.last_rev = rev.to_string();
            }
            doc.pending_remote_rev.clear();
            doc.last_synced_at = now_ms();
        })
    }

    fn quiet_apply_remote(
        &self,
        id: &ItemId,
        markdown: &str,
        rev: &str,
        synced_at: i64,
    ) -> Result<QuietApplyOutcome> {
        let _guard = self.write_guard()?;
        let located = self.locate(id)?;
        let mut item = read_item_json(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Err(CoreError::Unsupported("只有文章剪藏有正文".to_string()));
        }
        let doc = item
            .quiet_doc
            .clone()
            .ok_or_else(|| CoreError::Unsupported("条目未关联 Quiet 文档".to_string()))?;
        let files = located.dir.join("files");
        fs::create_dir_all(&files)?;
        let markdown_path = files.join("content.md");
        let old = fs::read_to_string(&markdown_path).unwrap_or_default();
        if !old.trim().is_empty() && markdown.trim().is_empty() {
            return Err(CoreError::Unsupported(
                "远端正文为空，已拒绝覆盖本地正文".to_string(),
            ));
        }
        let old_clean = crate::article::scrub_share_token_urls_in_text(&old);
        let cleaned_markdown = crate::article::scrub_share_token_urls_in_text(markdown);
        let markdown = cleaned_markdown.as_str();

        // 写回前先备份当前本地正文：误操作随时可从「版本历史」回退。
        let versions = located.dir.join("versions");
        fs::create_dir_all(&versions)?;
        let backup_rev = if doc.last_rev.is_empty() {
            "local".to_string()
        } else {
            doc.last_rev.clone()
        };
        let backup_file = quiet_version_file_name(synced_at, &format!("local-{backup_rev}"));
        let header = serde_json::json!({
            "rev": backup_rev,
            "synced_at": synced_at,
            "doc": doc.path,
            "backup": true,
        });
        let backup_body = format!("<!-- fullfold-quiet-version {header} -->\n\n{old_clean}");
        atomic_write(&versions.join(&backup_file), backup_body.as_bytes())?;
        prune_quiet_versions(&versions);

        crate::sync::mark_dirty_id(self, id)?;
        atomic_write(&markdown_path, markdown.as_bytes())?;
        // 结合旧正文上下文与原偏移就近重锚既有高亮（避开同引文前序已占用区间）；
        // 找不到的保持原偏移，阅读器渲染会再按 quote 兜底一次，不会画错到无关段落。
        reanchor_highlights(&old_clean, markdown, &mut item.highlights);
        if let Some(doc) = item.quiet_doc.as_mut() {
            doc.last_rev = rev.to_string();
            doc.last_synced_at = synced_at;
            doc.pending_remote_rev.clear();
        }
        crate::model::scrub_public_item_fields(&mut item);
        let was_dirty = self.mark_dirty()?;
        write_item_json(&located.dir, &item)?;
        {
            let db = self.db()?;
            // 先刷新正文/正文列再写可编辑字段，让合并搜索列用新正文而非旧缓存。
            db.update_article_body(&item.id, markdown)?;
            db.update_fields(&item, located.trashed)?;
            let slots = crate::clip_images::article_image_slots(&item, Some(markdown));
            db.replace_clip_article_rows(&item.id, &slots)?;
        }
        self.finish_mutation(was_dirty)?;
        crate::sync::record_content_changed(self, &located.dir)?;
        Ok(QuietApplyOutcome {
            item: item.to_item()?,
            backup: QuietVersion {
                file: backup_file,
                rev: backup_rev,
                synced_at,
                bytes: backup_body.len() as u64,
                doc: doc.path.clone(),
            },
        })
    }

    fn quiet_save_version(
        &self,
        id: &ItemId,
        rev: &str,
        doc_path: &str,
        synced_at: i64,
        content: &str,
        advance_pointer: bool,
    ) -> Result<QuietVersion> {
        let _guard = self.write_guard()?;
        let located = self.locate(id)?;
        let mut item = read_item_json(&located.dir)?;
        if item.quiet_doc.is_none() {
            return Err(CoreError::Unsupported("条目未关联 Quiet 文档".to_string()));
        }
        let dir = located.dir.join("versions");
        fs::create_dir_all(&dir)?;
        let file = quiet_version_file_name(synced_at, rev);
        let header = serde_json::json!({
            "rev": rev,
            "synced_at": synced_at,
            "doc": doc_path,
        });
        let cleaned_content = crate::article::scrub_share_token_urls_in_text(content);
        let body = format!("<!-- fullfold-quiet-version {header} -->\n\n{cleaned_content}");
        atomic_write(&dir.join(&file), body.as_bytes())?;
        prune_quiet_versions(&dir);
        if advance_pointer {
            if let Some(doc) = item.quiet_doc.as_mut() {
                doc.last_rev = rev.to_string();
                doc.last_synced_at = synced_at;
            }
        }
        crate::model::scrub_public_item_fields(&mut item);
        let was_dirty = self.mark_dirty()?;
        write_item_json(&located.dir, &item)?;
        self.db()?.update_fields(&item, located.trashed)?;
        self.finish_mutation(was_dirty)?;
        Ok(QuietVersion {
            file,
            rev: rev.to_string(),
            synced_at,
            bytes: body.len() as u64,
            doc: doc_path.to_string(),
        })
    }

    fn quiet_versions(&self, id: &ItemId) -> Result<Vec<QuietVersion>> {
        let located = self.locate(id)?;
        let dir = located.dir.join("versions");
        let Ok(entries) = fs::read_dir(&dir) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("md") {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let meta = read_version_header(&path)
                .unwrap_or_else(|| version_meta_from_name(name));
            out.push(QuietVersion {
                file: name.to_string(),
                rev: meta.rev,
                synced_at: meta.synced_at,
                bytes,
                doc: meta.doc,
            });
        }
        out.sort_by(|a, b| {
            b.synced_at
                .cmp(&a.synced_at)
                .then_with(|| b.file.cmp(&a.file))
        });
        Ok(out)
    }

    fn quiet_version_read(&self, id: &ItemId, file: &str) -> Result<String> {
        if file.is_empty()
            || file.contains('/')
            || file.contains('\\')
            || file.contains(':')
            || file.contains("..")
            || !file.ends_with(".md")
        {
            return Err(CoreError::Unsupported("非法的版本文件名".to_string()));
        }
        let located = self.locate(id)?;
        let path = located.dir.join("versions").join(file);
        let bytes = fs::read(&path)?;
        String::from_utf8(bytes)
            .map_err(|_| CoreError::Corrupt("版本文件不是 UTF-8".to_string()))
    }

    fn import(
        &self,
        sources: Vec<ImportSource>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<ImportReport> {
        self.import_inner(sources, None, progress)
    }

    fn import_cancelable(
        &self,
        sources: Vec<ImportSource>,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<ImportReport> {
        self.import_inner(sources, Some(cancel), progress)
    }

    #[cfg(not(target_family = "wasm"))]
    fn scan_folder_import(
        &self,
        source_root: &Path,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(&str),
    ) -> Result<crate::folder_import::FolderScan> {
        Fullfold::scan_folder_import(self, source_root, cancel, progress)
    }

    #[cfg(not(target_family = "wasm"))]
    fn scan_eagle_import(
        &self,
        library_root: &Path,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(&str),
    ) -> Result<crate::folder_import::EagleScan> {
        Fullfold::scan_eagle_import(self, library_root, cancel, progress)
    }

    #[cfg(not(target_family = "wasm"))]
    fn import_folder_tree(
        &self,
        options: &crate::folder_import::FolderImportOptions,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(crate::folder_import::MigrationProgress),
    ) -> Result<crate::folder_import::MigrationReport> {
        Fullfold::import_folder_tree(self, options, cancel, progress)
    }

    #[cfg(not(target_family = "wasm"))]
    fn import_eagle_library(
        &self,
        options: &crate::folder_import::EagleImportOptions,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(crate::folder_import::MigrationProgress),
    ) -> Result<crate::folder_import::MigrationReport> {
        Fullfold::import_eagle_library(self, options, cancel, progress)
    }

    #[cfg(not(target_family = "wasm"))]
    fn scan_library_export(&self, dest: &Path, markdown: bool) -> Result<crate::library_export::ExportScan> {
        Fullfold::scan_library_export(self, dest, markdown)
    }

    #[cfg(not(target_family = "wasm"))]
    fn export_library(
        &self,
        dest: &Path,
        options: &crate::library_export::LibraryExportOptions,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(crate::folder_import::MigrationProgress),
    ) -> Result<crate::library_export::LibraryExportReport> {
        Fullfold::export_library(self, dest, options, cancel, progress)
    }

    fn cache_usage(&self) -> Result<CacheUsage> {
        let cache = self.meta_dir.join("cache");
        let index = fs::metadata(self.meta_dir.join("index.db"))
            .map(|m| m.len())
            .unwrap_or(0);
        let thumbs_bytes = crate::cache::tracked_cache_subdirs(&cache)
            .iter()
            .map(|dir| dir_size_bytes(dir))
            .fold(0u64, u64::saturating_add);
        Ok(CacheUsage {
            thumbs_bytes,
            index_bytes: index,
        })
    }

    fn disk_space_report(&self) -> Result<DiskSpaceReport> {
        Ok(crate::disk_space::scan(&self.root, &self.meta_dir))
    }

    fn safe_clean(&self) -> Result<SafeCleanOutcome> {
        let _guard = self.write_guard()?;
        crate::disk_space::safe_clean(&self.root, &self.meta_dir)
    }

    fn release_offline_videos(&self, targets: &[VideoReleaseTarget]) -> Result<VideoReleaseOutcome> {
        self.release_offline_video_targets(targets)
    }

    fn clear_cache(&self) -> Result<u64> {
        let _guard = self.write_guard()?;
        let cache = self.meta_dir.join("cache");
        let freed = crate::cache::tracked_cache_subdirs(&cache)
            .iter()
            .map(|dir| dir_size_bytes(dir))
            .fold(0u64, u64::saturating_add);
        for dir in crate::cache::tracked_cache_subdirs(&cache) {
            match fs::remove_dir_all(&dir) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        fs::create_dir_all(cache.join("thumbs"))?;
        self.recover_video_downloads();
        Ok(freed)
    }

    #[cfg(fullfold_dev_edition)]
    fn dev_samples_seed(
        &self,
        ffmpeg: Option<&std::path::Path>,
    ) -> Result<crate::dev_samples::DevSeedOutcome> {
        crate::dev_samples::seed_if_needed(self, ffmpeg)
    }

    #[cfg(fullfold_dev_edition)]
    fn dev_samples_reset(&self) -> Result<usize> {
        crate::dev_samples::reset(self)
    }

    #[cfg(fullfold_dev_edition)]
    fn dev_samples_manifest(&self) -> Option<crate::dev_samples::DevSamplesManifest> {
        crate::dev_samples::read_manifest(&self.info().root)
    }

    fn find_article_by_source_url(&self, source_url: &str) -> Result<Option<ItemId>> {
        let norm = article::normalize_url(Some(source_url.trim()));
        if norm.is_empty() {
            return Ok(None);
        }
        let candidates = self.db()?.article_ids_by_source_url(&norm)?;
        for candidate in candidates {
            let Ok(located) = self.locate(&candidate) else {
                continue;
            };
            if located.trashed {
                continue;
            }
            let Ok(existing) = read_item_json(&located.dir) else {
                continue;
            };
            if existing.chat.is_none() {
                return Ok(Some(candidate));
            }
        }
        Ok(None)
    }

    fn preview_article_recapture(
        &self,
        existing: &ItemId,
        payload: &CapturePayload,
    ) -> Result<crate::recapture::RecapturePreview> {
        Fullfold::preview_article_recapture(self, existing, payload)
    }

    fn apply_article_recapture(
        &self,
        existing: &ItemId,
        payload: &CapturePayload,
        choice: crate::recapture::RecaptureChoice,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport> {
        Fullfold::apply_article_recapture(self, existing, payload, choice, progress)
    }

    fn save_capture(
        &self,
        payload: &CapturePayload,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport> {
        self.ensure_writable()?;
        let max_images = if payload.kind == CaptureKind::Article {
            capture::MAX_ARTICLE_IMAGES
        } else {
            capture::MAX_PAGE_IMAGES
        };
        if payload.images.len() > max_images {
            return Err(CoreError::Unsupported(format!(
                "图片数量超过上限 {}",
                max_images
            )));
        }
        if payload.kind == CaptureKind::Article {
            let article = payload
                .article
                .as_ref()
                .ok_or_else(|| CoreError::Unsupported("文章捕获缺少 article".to_string()))?;
            if article.markdown.len() > capture::MAX_MARKDOWN_BYTES {
                return Err(CoreError::Unsupported("文章 Markdown 超过 1MB".to_string()));
            }
            if article.html.len() > capture::MAX_HTML_BYTES {
                return Err(CoreError::Unsupported("文章 HTML 超过 16MB".to_string()));
            }
            if article.quote_avatars.len() > capture::MAX_QUOTE_AVATARS {
                return Err(CoreError::Unsupported("引用作者头像超过数量上限".to_string()));
            }
            if let Some(template) = article.template.as_ref() {
                template.validate_limits().map_err(|error| match error {
                    crate::TemplateLimitError::TooLarge(code) => {
                        CoreError::Unsupported(format!("模板超过限额：{code}"))
                    }
                    crate::TemplateLimitError::Invalid(code) => {
                        CoreError::Unsupported(format!("模板结构无效：{code}"))
                    }
                })?;
            }
            // 普通网页先查重：命中则零下载直接返回；但如果用户选择「强制重抓」，继续走
            // 补图/换快照流程（重复说明正文没变，只是补上次没抓到的资源）。
            // AI 对话不走这条通用预查重：不同保存范围正文可能逐字相同（如选轮全选与整场），
            // 统一交给 capture_article_inner 按「平台 + 范围 + 来源 + 预测正文哈希」处理。
            if article.chat.is_none() {
                let source_url_norm = article::normalize_url(Some(payload.source.url.trim()));
                let markdown_sha = hex_lower(&Sha256::digest(crate::article::scrub_share_token_urls_in_text(&article.markdown).as_bytes()));
                let guard = self.write_guard()?;
                let duplicate =
                    self.find_plain_article_duplicate(&source_url_norm, &markdown_sha)?;
                if let Some(existing) = duplicate
                    && !payload.refresh
                {
                    let mut warnings =
                        self.apply_duplicate_article_meta_locked(&existing, payload)?;
                    if let Some(warning) = article_source_warning(payload.source.url.trim()) {
                        push_capture_warning(&mut warnings, warning);
                    }
                    drop(guard);
                    let title = {
                        let from_source = payload.source.title.trim();
                        if from_source.is_empty() {
                            article::first_heading(&crate::article::scrub_share_token_urls_in_text(&article.markdown))
                                .unwrap_or_else(|| "未命名文章".to_string())
                        } else {
                            from_source.to_string()
                        }
                    };
                    progress(ImportProgress {
                        done: 1,
                        total: 1,
                        current: title,
                        duplicates: 1,
                        failed: 0,
                    });
                    return Ok(CaptureReport {
                        duplicates: 1,
                        items: vec![existing],
                        warnings,
                        ..Default::default()
                    });
                }
            }
        }

        // 在拿到 write_guard 之前完成所有图片解码/下载，不阻塞其他读写操作。
        let referer = clean_option(Some(payload.source.url.as_str()));
        let mut resolved: HashMap<String, DownloadResult> = HashMap::new();
        let mut resolved_live: HashMap<String, capture::LiveVideoResolution> = HashMap::new();
        for (idx, image) in payload.images.iter().enumerate() {
            let key = capture_image_key(idx, image);
            let live = capture::resolve_live_video(image, referer.as_deref());
            if !matches!(live, capture::LiveVideoResolution::NotRequested) {
                resolved_live.insert(key.clone(), live);
            }
            if resolved.contains_key(&key) {
                continue;
            }
            let outcome = capture::resolve_image(image, referer.as_deref());
            resolved.insert(key, outcome);
        }
        if payload.kind == CaptureKind::Article {
            resolve_video_poster_fallbacks(payload, &mut resolved);
        }

        let mut events = Vec::new();
        let guard = self.write_guard()?;
        let was_dirty = self.mark_dirty()?;
        let mut record = |event| events.push(event);
        let result = match payload.kind {
            CaptureKind::Images => {
                self.capture_images(payload, &resolved, &resolved_live, &mut record)
            }
            CaptureKind::Article => self.capture_article(payload, &resolved, &mut record),
        };
        let _ = self.finish_mutation(was_dirty);
        drop(guard);
        for event in events {
            progress(event);
        }
        result
    }

    fn save_video_clipping(
        &self,
        request: &crate::video::VideoClippingRequest,
    ) -> std::result::Result<crate::video::VideoIntakeOutcome, crate::video::VideoError> {
        // 封面下载在 store_video_clipping 内部、拿写锁之前完成，避免占锁联网。
        self.store_video_clipping(request)
    }

    fn download_video(
        &self,
        id: &ItemId,
        tools: &crate::video::VideoToolset,
        options: &crate::video::VideoDownloadOptions,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(crate::video::VideoDownloadEvent),
    ) -> std::result::Result<crate::video::VideoDownloadSummary, crate::video::VideoError> {
        // 网络请求和媒体处理在写事务之外，发布时统一更新文件、条目和索引。
        self.download_video_file(id, tools, options, cancel, progress)
    }

    fn download_video_at(
        &self,
        id: &ItemId,
        video_id: &str,
        tools: &crate::video::VideoToolset,
        options: &crate::video::VideoDownloadOptions,
        cancel: &std::sync::atomic::AtomicBool,
        progress: &mut dyn FnMut(crate::video::VideoDownloadEvent),
    ) -> std::result::Result<crate::video::VideoDownloadSummary, crate::video::VideoError> {
        self.download_item_video(id, video_id, tools, options, cancel, progress)
    }

    fn video_state(&self, id: &ItemId) -> Result<crate::video::VideoState> {
        self.video_state_of(id)
    }

    fn delete_video_file(
        &self,
        id: &ItemId,
        video_id: Option<&str>,
    ) -> Result<crate::video::DeletedVideoFile> {
        self.delete_item_video_file(id, video_id)
    }

    fn cleanup_video_partials(&self, ids: &[ItemId]) -> usize {
        self.cleanup_item_video_partials(ids)
    }

    fn article(&self, id: &ItemId) -> Result<ArticleDoc> {
        let located = self.locate(id)?;
        let (item, metadata_reason) = read_item_json_with_audit(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Err(CoreError::Unsupported(format!("条目 {id} 不是文章")));
        }
        let markdown_path = located.dir.join("files").join("content.md");
        if !markdown_path.is_file() {
            return Err(CoreError::Corrupt(format!("文章 {id} 缺少正文文件")));
        }
        let (content, quarantine) =
            self.project_public_content(id, &located.dir, metadata_reason)?;
        if let Some(found) = quarantine {
            return Ok(ArticleDoc {
                markdown_path,
                html_path: None,
                text: crate::article::quarantine_notice_text(),
                quarantine: Some(found),
            });
        }
        let snapshot = self.project_public_snapshot(id, &located.dir, metadata_reason)?;
        if let Some(found) = snapshot.quarantine {
            return Ok(ArticleDoc {
                markdown_path,
                html_path: None,
                text: crate::article::quarantine_notice_text(),
                quarantine: Some(found),
            });
        }
        let content = content.unwrap_or_default();
        Ok(ArticleDoc {
            markdown_path,
            html_path: snapshot.snapshot,
            text: article::plain_text(&content),
            quarantine: None,
        })
    }

    fn article_markdown(&self, id: &ItemId) -> Result<String> {
        self.article_markdown_for_export(id, false, "")?
            .ok_or_else(|| CoreError::Unsupported(format!("条目 {id} 不是文章")))
    }

    fn article_reading(&self, id: &ItemId) -> Result<ArticleReading> {
        let located = self.locate(id)?;
        let (item, metadata_reason) = read_item_json_with_audit(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Err(CoreError::Unsupported(format!("条目 {id} 不是文章")));
        }
        let markdown_path = located.dir.join("files").join("content.md");
        if !markdown_path.is_file() {
            return Err(CoreError::Corrupt(format!("文章 {id} 缺少正文文件")));
        }
        let (content, quarantine) =
            self.project_public_content(id, &located.dir, metadata_reason)?;
        if let Some(found) = quarantine {
            return Ok(ArticleReading {
                markdown: None,
                snapshot: None,
                snapshot_available: false,
                quarantine: Some(found),
            });
        }
        let snapshot_available = located.dir.join("files").join("snapshot.html").is_file();
        Ok(ArticleReading {
            markdown: content,
            snapshot: None,
            snapshot_available,
            quarantine: None,
        })
    }

    fn article_snapshot(&self, id: &ItemId) -> Result<ArticleSnapshot> {
        let located = self.locate(id)?;
        let (item, metadata_reason) = read_item_json_with_audit(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Err(CoreError::Unsupported(format!("条目 {id} 不是文章")));
        }
        self.project_public_snapshot(id, &located.dir, metadata_reason)
    }

    fn export_quiet(&self, id: &ItemId) -> Result<QuietExport> {
        let located = self.locate(id)?;
        let (item, metadata_reason) = read_item_json_with_audit(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Err(CoreError::Unsupported(format!("条目 {id} 不是文章")));
        }
        let (markdown, quarantine) = public_article_markdown(&located.dir, metadata_reason)?;
        let (image_widths, image_dims) = quiet_image_export_meta(&item);
        let report = article::quiet_export_report(
            &located.dir,
            &item.title,
            &markdown,
            &image_widths,
            &image_dims,
            item.source_url.as_deref(),
            item.author.as_deref(),
            item.published_at.as_deref(),
            &item.tags,
            Some(item.added_at.as_str()),
            &item.note,
            item.cover.as_deref(),
            &item.highlights,
            item.excerpt.as_deref(),
        );
        Ok(QuietExport {
            xml: report.xml,
            quarantine,
            assets: report.assets,
            asset_names: report.asset_names,
            unplaced: report.unplaced,
            blocks: report.blocks,
        })
    }

    fn export_quiet_docxml(
        &self,
        id: &ItemId,
        include_highlights: bool,
    ) -> Result<QuietExport> {
        let located = self.locate(id)?;
        let (item, metadata_reason) = read_item_json_with_audit(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Err(CoreError::Unsupported(format!("条目 {id} 不是文章")));
        }
        let (markdown, quarantine) = public_article_markdown(&located.dir, metadata_reason)?;
        let empty: Vec<crate::api::Highlight> = Vec::new();
        let highlights = if include_highlights {
            &item.highlights
        } else {
            &empty
        };
        let (image_widths, image_dims) = quiet_image_export_meta(&item);
        let report = article::quiet_export_report(
            &located.dir,
            &item.title,
            &markdown,
            &image_widths,
            &image_dims,
            item.source_url.as_deref(),
            item.author.as_deref(),
            item.published_at.as_deref(),
            &item.tags,
            Some(item.added_at.as_str()),
            &item.note,
            item.cover.as_deref(),
            highlights,
            item.excerpt.as_deref(),
        );
        Ok(QuietExport {
            xml: report.xml,
            quarantine,
            assets: report.assets,
            asset_names: report.asset_names,
            unplaced: report.unplaced,
            blocks: report.blocks,
        })
    }

    fn export_quiet_markdown(
        &self,
        id: &ItemId,
        include_highlights: bool,
    ) -> Result<QuietMarkdownExport> {
        let located = self.locate(id)?;
        let (item, metadata_reason) = read_item_json_with_audit(&located.dir)?;
        let mut quarantine = metadata_reason;
        let (markdown, assets) = if item.kind == ItemKind::Article {
            let (markdown, reason) = public_article_markdown(&located.dir, metadata_reason)?;
            quarantine = reason;
            let (image_widths, image_dims) = quiet_image_export_meta(&item);
            article::quiet_markdown_article(
                &located.dir,
                &item.title,
                &markdown,
                &image_widths,
                &image_dims,
                item.source_url.as_deref(),
                item.author.as_deref(),
                item.published_at.as_deref(),
                &item.tags,
                Some(item.added_at.as_str()),
                item.excerpt.as_deref(),
                item.cover.as_deref(),
                &item.note,
                &item.highlights,
                include_highlights,
            )
        } else if item.kind == ItemKind::Video {
            // 视频没有可导出的图片正文：宁可明确拒绝，也不要把封面或原片当图片发出去。
            return Err(CoreError::Unsupported(
                "视频暂不支持导出到 Quiet".to_string(),
            ));
        } else {
            // Quiet 只复制 jpeg/png/gif/webp/bmp：SVG/TIFF/BMP/ICO 用派生 PNG 导出，
            // 原文件仍留在图库里，不影响数据真相。
            let display = display_source(&located.dir)
                .ok_or_else(|| CoreError::Corrupt(format!("条目 {id} 缺少原图")))?;
            article::quiet_markdown_image(
                &display,
                &item.title,
                &item.note,
                item.source_url.as_deref(),
            )
        };
        Ok(QuietMarkdownExport {
            title: item.title,
            markdown,
            quarantine,
            assets,
        })
    }

    fn translation_load(
        &self,
        key: &crate::translate::TranslationKey,
    ) -> Result<Vec<crate::translate::TranslationRecord>> {
        self.db()?.translations_load(key)
    }

    fn translation_save(
        &self,
        key: &crate::translate::TranslationKey,
        rows: &[crate::translate::TranslationRecord],
    ) -> Result<()> {
        self.ensure_writable()?;
        self.db()?.translations_save(key, rows)
    }

    fn translation_titles(
        &self,
        target_lang: &str,
        engine_key: &str,
    ) -> Result<std::collections::HashMap<ItemId, String>> {
        let lang = crate::translate::normalize_target_lang(target_lang);
        self.db()?.translation_titles(&lang, engine_key)
    }

    fn translation_cache_usage(&self) -> Result<u64> {
        self.db()?.translations_usage()
    }

    fn translation_cache_clear(&self) -> Result<u64> {
        self.ensure_writable()?;
        self.db()?.translations_clear()
    }

    fn article_markdown_for_export(
        &self,
        id: &ItemId,
        bilingual: bool,
        target_lang: &str,
    ) -> Result<Option<String>> {
        let located = self.locate(id)?;
        let (item, metadata_reason) = read_item_json_with_audit(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Ok(None);
        }
        let (markdown, quarantine) = public_article_markdown(&located.dir, metadata_reason)?;
        if quarantine.is_some() {
            return Ok(Some(markdown));
        }
        if !bilingual {
            return Ok(Some(markdown));
        }
        Ok(Some(self.bilingual_article_markdown(id, &markdown, target_lang)?))
    }

    fn export_quiet_docxml_bilingual(
        &self,
        id: &ItemId,
        include_highlights: bool,
        target_lang: &str,
    ) -> Result<QuietExport> {
        let located = self.locate(id)?;
        let (item, metadata_reason) = read_item_json_with_audit(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Err(CoreError::Unsupported(format!("条目 {id} 不是文章")));
        }
        let (markdown, quarantine) = public_article_markdown(&located.dir, metadata_reason)?;
        let markdown = if quarantine.is_some() {
            markdown
        } else {
            self.bilingual_article_markdown(id, &markdown, target_lang)?
        };
        let empty: Vec<crate::api::Highlight> = Vec::new();
        let highlights = if include_highlights {
            &item.highlights
        } else {
            &empty
        };
        let (image_widths, image_dims) = quiet_image_export_meta(&item);
        let report = article::quiet_export_report(
            &located.dir,
            &item.title,
            &markdown,
            &image_widths,
            &image_dims,
            item.source_url.as_deref(),
            item.author.as_deref(),
            item.published_at.as_deref(),
            &item.tags,
            Some(item.added_at.as_str()),
            &item.note,
            item.cover.as_deref(),
            highlights,
            item.excerpt.as_deref(),
        );
        Ok(QuietExport {
            xml: report.xml,
            quarantine,
            assets: report.assets,
            asset_names: report.asset_names,
            unplaced: report.unplaced,
            blocks: report.blocks,
        })
    }

    fn export_quiet_markdown_bilingual(
        &self,
        id: &ItemId,
        include_highlights: bool,
        target_lang: &str,
    ) -> Result<QuietMarkdownExport> {
        let located = self.locate(id)?;
        let (item, metadata_reason) = read_item_json_with_audit(&located.dir)?;
        let mut quarantine = metadata_reason;
        let (markdown, assets) = if item.kind == ItemKind::Article {
            let (markdown, reason) = public_article_markdown(&located.dir, metadata_reason)?;
            quarantine = reason;
            let markdown = if quarantine.is_some() {
                markdown
            } else {
                self.bilingual_article_markdown(id, &markdown, target_lang)?
            };
            let (image_widths, image_dims) = quiet_image_export_meta(&item);
            article::quiet_markdown_article(
                &located.dir,
                &item.title,
                &markdown,
                &image_widths,
                &image_dims,
                item.source_url.as_deref(),
                item.author.as_deref(),
                item.published_at.as_deref(),
                &item.tags,
                Some(item.added_at.as_str()),
                item.excerpt.as_deref(),
                item.cover.as_deref(),
                &item.note,
                &item.highlights,
                include_highlights,
            )
        } else if item.kind == ItemKind::Video {
            return Err(CoreError::Unsupported(
                "视频暂不支持导出到 Quiet".to_string(),
            ));
        } else {
            let display = display_source(&located.dir)
                .ok_or_else(|| CoreError::Corrupt(format!("条目 {id} 缺少原图")))?;
            article::quiet_markdown_image(
                &display,
                &item.title,
                &item.note,
                item.source_url.as_deref(),
            )
        };
        Ok(QuietMarkdownExport {
            title: item.title,
            markdown,
            quarantine,
            assets,
        })
    }

    fn export_quiet_bilingual(&self, id: &ItemId, target_lang: &str) -> Result<QuietExport> {
        let located = self.locate(id)?;
        let (item, metadata_reason) = read_item_json_with_audit(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Err(CoreError::Unsupported(format!("条目 {id} 不是文章")));
        }
        let (markdown, quarantine) = public_article_markdown(&located.dir, metadata_reason)?;
        let markdown = if quarantine.is_some() {
            markdown
        } else {
            self.bilingual_article_markdown(id, &markdown, target_lang)?
        };
        let (image_widths, image_dims) = quiet_image_export_meta(&item);
        let report = article::quiet_export_report(
            &located.dir,
            &item.title,
            &markdown,
            &image_widths,
            &image_dims,
            item.source_url.as_deref(),
            item.author.as_deref(),
            item.published_at.as_deref(),
            &item.tags,
            Some(item.added_at.as_str()),
            &item.note,
            item.cover.as_deref(),
            &item.highlights,
            item.excerpt.as_deref(),
        );
        Ok(QuietExport {
            xml: report.xml,
            quarantine,
            assets: report.assets,
            asset_names: report.asset_names,
            unplaced: report.unplaced,
            blocks: report.blocks,
        })
    }

    fn find_by_source_url(&self, url: &str) -> Result<Option<ItemId>> {
        let norm = article::normalize_url(Some(url));
        self.db()?.find_by_source_url(&norm)
    }

    fn article_image_statuses(
        &self,
        article_id: &ItemId,
        dests: &[String],
    ) -> Result<Vec<crate::api::ArticleImageStatus>> {
        self.article_image_statuses_impl(article_id, dests)
    }

    fn adopt_article_image(
        &self,
        article_id: &ItemId,
        dest: &str,
    ) -> Result<crate::api::AdoptImageOutcome> {
        self.adopt_article_image_impl(article_id, dest)
    }

    fn save_article_image_copy(
        &self,
        article_id: &ItemId,
        dest: &str,
    ) -> Result<crate::api::AdoptImageOutcome> {
        self.save_article_image_copy_impl(article_id, dest)
    }

    fn restore_adopted_image(
        &self,
        article_id: &ItemId,
        dest: &str,
        item_id: &ItemId,
    ) -> Result<()> {
        self.restore_adopted_image_impl(article_id, dest, item_id)
    }

    fn item_sources(
        &self,
        gallery_item_id: &ItemId,
    ) -> Result<Vec<crate::api::ResolvedItemSource>> {
        self.item_sources_impl(gallery_item_id)
    }

    fn clip_images(&self) -> Result<crate::api::ClipImageCatalog> {
        self.clip_images_impl()
    }

    fn clip_images_page(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<crate::api::ClipImagePage> {
        self.clip_images_page_impl(offset, limit, true)
    }

    fn clip_images_page_with_reset(
        &self,
        offset: usize,
        limit: usize,
        reset_unreadable_retry_cursor: bool,
    ) -> Result<crate::api::ClipImagePage> {
        self.clip_images_page_impl(offset, limit, reset_unreadable_retry_cursor)
    }

    fn clip_images_backfill_step(
        &self,
        limit: usize,
    ) -> Result<crate::api::ClipImageBackfill> {
        self.clip_images_backfill_step_impl(limit)
    }

    fn clip_images_retry_unreadable_step(
        &self,
        limit: usize,
    ) -> Result<crate::api::ClipImageBackfill> {
        self.clip_images_retry_unreadable_step_impl(limit)
    }

    fn patch(&self, id: &ItemId, patch: &Patch) -> Result<Item> {
        let guard = self.write_guard()?;
        let library = self.disk_library(&guard.disk)?;
        self.patch_one(id, patch, &library)
    }

    fn source_paths_with_prefix(&self, prefix: &str) -> Result<Vec<String>> {
        self.db()?.source_paths_with_prefix(prefix)
    }

    fn patch_many(&self, ids: &[ItemId], patch: &Patch) -> Result<()> {
        let guard = self.write_guard()?;
        let library = self.disk_library(&guard.disk)?;
        for id in ids {
            self.patch_one(id, patch, &library)?;
        }
        Ok(())
    }

    fn trash(&self, ids: &[ItemId]) -> Result<()> {
        let outcome = self.trash_outcome(ids)?;
        if let Some(error) = outcome.error {
            return Err(CoreError::Io(std::io::Error::other(error)));
        }
        Ok(())
    }

    fn trash_outcome(&self, ids: &[ItemId]) -> Result<ItemOpOutcome> {
        let _guard = self.write_guard()?;
        let trash = self.meta_dir.join("trash");
        fs::create_dir_all(&trash)?;
        let mut outcome = ItemOpOutcome::default();
        for id in ids {
            let result = (|| -> Result<bool> {
                let located = self.locate(id)?;
                if located.trashed {
                    return Ok(false);
                }
                let mut item = read_item_json(&located.dir)?;
                set_deleted_at(&mut item, Some(now_ms()));
                let target = trash.join(id);
                if target.exists() {
                    return Err(CoreError::Corrupt(format!(
                        "回收站已有同 ID 目录：{}",
                        target.display()
                    )));
                }
                self.move_trash_item_locked(&located.dir, &target, &item, write_item_json)?;
                Ok(true)
            })();
            match result {
                Ok(true) => outcome.succeeded.push(id.clone()),
                Ok(false) => {}
                Err(error) => {
                    outcome.failed += 1;
                    if outcome.error.is_none() {
                        outcome.error = Some(error.to_string());
                    }
                }
            }
        }
        Ok(outcome)
    }

    fn restore(&self, ids: &[ItemId]) -> Result<()> {
        let outcome = self.restore_outcome(ids)?;
        if let Some(error) = outcome.error {
            return Err(CoreError::Io(std::io::Error::other(error)));
        }
        Ok(())
    }

    fn restore_outcome(&self, ids: &[ItemId]) -> Result<ItemOpOutcome> {
        let _guard = self.write_guard()?;
        let mut outcome = ItemOpOutcome::default();
        for id in ids {
            match self.restore_one_locked(id) {
                Ok(true) => outcome.succeeded.push(id.clone()),
                Ok(false) => {}
                Err(error) => {
                    outcome.failed += 1;
                    if outcome.error.is_none() {
                        outcome.error = Some(error.to_string());
                    }
                }
            }
        }
        Ok(outcome)
    }

    fn purge(&self, ids: &[ItemId]) -> Result<usize> {
        let outcome = self.purge_outcome(ids)?;
        if let Some(error) = outcome.error {
            return Err(CoreError::Io(std::io::Error::other(error)));
        }
        Ok(outcome.deleted.len())
    }

    fn empty_trash(&self) -> Result<Vec<ItemId>> {
        let outcome = self.empty_trash_outcome()?;
        if let Some(error) = outcome.error {
            return Err(CoreError::Io(std::io::Error::other(error)));
        }
        Ok(outcome.deleted)
    }

    fn trash_snapshot(&self) -> Result<crate::api::TrashSnapshot> {
        self.db()?.trash_snapshot()
    }

    fn purge_confirmed(&self, expected: &crate::api::TrashSnapshot) -> Result<Option<DeleteOutcome>> {
        let _guard = self.write_guard()?;
        if expected.is_empty() || &self.trash_snapshot()? != expected {
            return Ok(None);
        }
        self.purge_locked(&expected.keys().cloned().collect::<Vec<_>>()).map(Some)
    }

    fn purge_outcome(&self, ids: &[ItemId]) -> Result<DeleteOutcome> {
        let _guard = self.write_guard()?;
        self.purge_locked(ids)
    }

    fn empty_trash_outcome(&self) -> Result<DeleteOutcome> {
        let _guard = self.write_guard()?;
        self.purge_locked(&self.trash_snapshot()?.into_keys().collect::<Vec<_>>())
    }

    fn tags(&self) -> Result<Vec<TagCount>> {
        self.tags_for(None)
    }

    fn tags_for(&self, scope: Option<ScopeFilter>) -> Result<Vec<TagCount>> {
        let mut out = self.db()?.tags_for(scope)?;
        let library = self.lib()?;
        for saved in library.tags_for_scope(scope) {
            if !out.iter().any(|t| t.name == saved) {
                out.push(TagCount {
                    name: saved,
                    count: 0,
                    icon: None,
                    color: None,
                });
            }
        }
        for tag in &mut out {
            let (icon, color) = library.effective_tag_style(&tag.name);
            tag.icon = icon;
            tag.color = color;
        }
        out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
        Ok(out)
    }

    fn create_tag(&self, name: &str, scope: ScopeFilter) -> Result<String> {
        let guard = self.write_guard()?;
        let normalized = normalize_tags(&[name.trim_start_matches('#').to_string()])
            .into_iter()
            .next()
            .ok_or_else(|| CoreError::Unsupported("标签名不能为空".to_string()))?;
        self.update_library(&guard.disk, |seen, next| {
            if !check_tag_membership(seen, next, scope, &normalized, true)? {
                let list = next.tags_mut_for_scope(scope);
                list.push(normalized.clone());
                list.sort();
            }
            Ok(())
        })?;
        crate::sync::record_library_change(self)?;
        Ok(normalized)
    }

    fn delete_tag(&self, name: &str, scope: ScopeFilter) -> Result<()> {
        let guard = self.write_guard()?;
        let normalized = normalize_tags(&[name.trim_start_matches('#').to_string()])
            .into_iter()
            .next()
            .unwrap_or_default();
        if normalized.is_empty() {
            return Ok(());
        }
        self.update_library(&guard.disk, |seen, next| {
            if check_tag_membership(seen, next, scope, &normalized, false)? {
                next.tags_mut_for_scope(scope).retain(|tag| tag != &normalized);
            }
            // 删除保留墓碑：标签不再出现在任何空间的已存标签列表时，给已有样式打墓碑而非物理删除。
            let still_saved = next
                .clip_tags
                .iter()
                .chain(next.gallery_tags.iter())
                .any(|tag| tag == &normalized);
            if !still_saved
                && let Some(record) = next.tag_styles.get_mut(&normalized)
                && record.deleted_at.is_none()
            {
                let now = now_ms();
                record.deleted_at = Some(now);
                record.updated_at = Some(now);
                record.icon = None;
                record.color = None;
            }
            Ok(())
        })?;
        crate::sync::record_library_change(self)?;

        let affected = self.db()?.item_ids_with_tag(&normalized, scope)?;
        if !affected.is_empty() {
            let was_dirty = self.mark_dirty()?;
            for item_id in affected {
                let located = self.locate(&item_id)?;
                let mut item = read_item_json(&located.dir)?;
                item.tags.retain(|t| t.to_lowercase() != normalized);
                crate::sync::mark_dirty_id(self, &item_id)?;
                write_item_json(&located.dir, &item)?;
                self.db()?.update_fields(&item, located.trashed)?;
                crate::sync::record_updated(self, &located.dir)?;
            }
            self.finish_mutation(was_dirty)?;
        }
        Ok(())
    }

    fn folders(&self) -> Result<Vec<Folder>> {
        self.folders_for(None)
    }

    fn folders_for(&self, scope: Option<ScopeFilter>) -> Result<Vec<Folder>> {
        let library = self.lib()?;
        let counts = self.db()?.folder_counts_for(&library, scope)?;
        Ok(library.to_folders_for(&counts, scope))
    }

    fn create_folder(&self, name: &str, parent: Option<&FolderId>) -> Result<Folder> {
        self.create_folder_in(name, parent, ScopeFilter::Gallery)
    }

    fn create_folder_in(
        &self,
        name: &str,
        parent: Option<&FolderId>,
        scope: ScopeFilter,
    ) -> Result<Folder> {
        let guard = self.write_guard()?;
        let name = valid_folder_name(name)?;
        let record = self.update_library(&guard.disk, |seen, next| {
            let effective_scope = match parent {
                Some(parent_id) => folder_on_disk(seen, next, parent_id)?.scope,
                None => scope,
            };
            let record = FolderRecord {
                id: new_id("fld"),
                name,
                parent: parent.cloned(),
                scope: effective_scope,
                color: None,
                icon: None,
                updated_at: Some(now_ms()),
                deleted_at: None,
                extra: Default::default(),
            };
            next.folders.push(record.clone());
            Ok(record)
        })?;
        crate::sync::record_library_change(self)?;
        Ok(Folder {
            id: record.id,
            name: record.name,
            parent: record.parent,
            color: record.color,
            icon: sanitize_icon_spec(record.icon.as_ref()),
            item_count: 0,
        })
    }

    fn rename_folder(&self, id: &FolderId, name: &str) -> Result<Folder> {
        let guard = self.write_guard()?;
        let name = valid_folder_name(name)?;
        let record = self.update_library(&guard.disk, |seen, next| {
            check_folder_field(seen, next, id, |record| &record.name, &name)?;
            let record = next.folder_mut(id).expect("刚刚确认文件夹存在");
            if record.name != name {
                record.name = name;
                record.updated_at = Some(now_ms());
            }
            Ok(record.clone())
        })?;
        crate::sync::record_library_change(self)?;
        Ok(Folder {
            id: record.id,
            name: record.name,
            parent: record.parent,
            color: record.color,
            icon: sanitize_icon_spec(record.icon.as_ref()),
            item_count: self.folder_count(id)?,
        })
    }

    fn set_folder_color(&self, id: &FolderId, color: Option<&str>) -> Result<Folder> {
        let guard = self.write_guard()?;
        let color = normalize_folder_color(color)?;
        let record = self.update_library(&guard.disk, |seen, next| {
            check_folder_field(seen, next, id, |record| &record.color, &color)?;
            let record = next.folder_mut(id).expect("刚刚确认文件夹存在");
            if record.color != color {
                record.color = color;
                record.updated_at = Some(now_ms());
            }
            Ok(record.clone())
        })?;
        crate::sync::record_library_change(self)?;
        Ok(Folder {
            id: record.id,
            name: record.name,
            parent: record.parent,
            color: record.color,
            icon: sanitize_icon_spec(record.icon.as_ref()),
            item_count: self.folder_count(id)?,
        })
    }

    fn set_folder_style(
        &self,
        id: &FolderId,
        icon: Option<&IconSpec>,
        color: Option<&str>,
    ) -> Result<Folder> {
        let guard = self.write_guard()?;
        let icon = normalize_icon_spec(icon)?;
        let color = normalize_folder_color(color)?;
        let record = self.update_library(&guard.disk, |seen, next| {
            check_folder_field(seen, next, id, |record| &record.icon, &icon)?;
            check_folder_field(seen, next, id, |record| &record.color, &color)?;
            let record = next.folder_mut(id).expect("刚刚确认文件夹存在");
            if record.icon != icon || record.color != color {
                record.icon = icon;
                record.color = color;
                record.updated_at = Some(now_ms());
            }
            Ok(record.clone())
        })?;
        crate::sync::record_library_change(self)?;
        Ok(Folder {
            id: record.id,
            name: record.name,
            parent: record.parent,
            color: record.color,
            icon: sanitize_icon_spec(record.icon.as_ref()),
            item_count: self.folder_count(id)?,
        })
    }

    fn set_tag_style(
        &self,
        name: &str,
        _scope: ScopeFilter,
        icon: Option<&IconSpec>,
        color: Option<&str>,
    ) -> Result<()> {
        let guard = self.write_guard()?;
        let normalized = normalize_tag_name(name)
            .ok_or_else(|| CoreError::Unsupported("标签名不能为空".to_string()))?;
        let icon = normalize_icon_spec(icon)?;
        let color = normalize_tag_color(color)?;
        self.update_library(&guard.disk, |_, next| {
            let current = next.tag_styles.get(&normalized).cloned();
            match &current {
                None if icon.is_none() && color.is_none() => return Ok(()),
                Some(record)
                    if record.icon == icon
                        && record.color == color
                        && record.deleted_at.is_none() =>
                {
                    return Ok(());
                }
                _ => {}
            }
            let record = next.tag_styles.entry(normalized).or_default();
            if record.id.is_none() {
                record.id = Some(new_id("tag"));
            }
            record.icon = icon;
            record.color = color;
            record.deleted_at = None;
            record.updated_at = Some(now_ms());
            Ok(())
        })?;
        crate::sync::record_library_change(self)?;
        Ok(())
    }

    fn delete_folder(&self, id: &FolderId) -> Result<()> {
        let guard = self.write_guard()?;
        let txn = &guard.disk;
        if let Some(cleanup) = self.disk_library(txn)?.pending_folder_cleanup.remove(id) {
            self.complete_folder_cleanup(txn, [(id.clone(), cleanup)])?
                .map_or(Ok(()), Err)?;
            crate::sync::record_library_change(self)?;
            return Ok(());
        }
        {
            let mut index = self.db()?;
            if index.is_dirty()? {
                let scanned = index::scan(&self.root);
                ensure_no_future_item_schema(&self.root, scanned.failed)?;
                if scanned.failed > 0 || index.rebuild(&scanned, true, &mut |_, _, _| {})? > 0 {
                    return Err(CoreError::Corrupt("索引重建未完成，无法核对文件夹内的条目".into()));
                }
            }
        }
        let cleanup = self.update_library(txn, |seen, next| {
            let folders = folder_subtree_for_delete(seen, next, id)?;
            let db = self.db()?;
            let mut items = Vec::new();
            for item_id in db.item_ids_in_folders(&folders)? {
                if let Some(row) = db.row(&item_id)? {
                    items.push((item_id, row.added_at));
                }
            }
            next.folders.retain(|folder| !folders.contains(&folder.id));
            let cleanup = PendingFolderCleanup { folders, items };
            next.pending_folder_cleanup.insert(id.clone(), cleanup.clone());
            Ok(cleanup)
        })?;
        self.complete_folder_cleanup(txn, [(id.clone(), cleanup)])?
            .map_or(Ok(()), Err)?;
        crate::sync::record_library_change(self)?;
        Ok(())
    }

    fn delete_empty_folder(&self, id: &FolderId) -> Result<()> {
        let guard = self.write_guard()?;
        self.update_library(&guard.disk, |seen, next| {
            let ids = folder_subtree_for_delete(seen, next, id)?;
            if ids.len() > 1 || !self.db()?.item_ids_in_folders(&ids)?.is_empty() {
                return Err(CoreError::Unsupported(
                    "文件夹已有内容或子目录，无法撤回创建".to_string(),
                ));
            }
            next.folders.retain(|folder| folder.id != *id);
            Ok(())
        })?;
        crate::sync::record_library_change(self)?;
        Ok(())
    }

    fn move_folder(&self, id: &FolderId, new_parent: Option<&FolderId>) -> Result<Folder> {
        let guard = self.write_guard()?;
        let record = self.update_library(&guard.disk, |seen, next| {
            let new_parent = new_parent.cloned();
            check_folder_field(seen, next, id, |record| &record.parent, &new_parent)?;
            if let Some(parent) = &new_parent {
                if parent == id {
                    return Err(CoreError::Unsupported(
                        "不能把文件夹移到自己下面".to_string(),
                    ));
                }
                folder_on_disk(seen, next, parent)?;
                if next.is_descendant(parent, id) {
                    return Err(CoreError::Unsupported(
                        "不能把文件夹移到自己的子文件夹下面".to_string(),
                    ));
                }
            }
            let record = next.folder_mut(id).expect("刚刚确认文件夹存在");
            if record.parent != new_parent {
                record.parent = new_parent;
                record.updated_at = Some(now_ms());
            }
            Ok(record.clone())
        })?;
        crate::sync::record_library_change(self)?;
        Ok(Folder {
            id: record.id,
            name: record.name,
            parent: record.parent,
            color: record.color,
            icon: sanitize_icon_spec(record.icon.as_ref()),
            item_count: self.folder_count(id)?,
        })
    }

    fn thumbnail(&self, id: &ItemId, px: u32) -> Result<PathBuf> {
        let located = self.locate(id)?;
        let Some(display) = display_source(&located.dir) else {
            return Err(CoreError::Corrupt(format!("条目 {id} 缺少图片")));
        };
        let mtime = mtime_ms(&display);
        // 视频秒存条目的 sha256 为空，用条目 ID 兜底避免不同视频共用同一份缩略图缓存。
        let key = if located.row.sha256.trim().is_empty() {
            format!("vid-{id}")
        } else {
            located.row.sha256.clone()
        };
        thumb::ensure(&self.root, &display, &key, mtime, px)
    }

    fn card_cover(&self, id: &ItemId, px: u32) -> Result<PathBuf> {
        if px != crate::thumb_names::CARD_REQUEST_PX {
            return self.thumbnail(id, px);
        }
        let located = self.locate(id)?;
        let Ok(item) = read_item_json(&located.dir) else {
            return self.thumbnail(id, px);
        };
        if item.kind != ItemKind::Article || item.cover.is_none() {
            return self.thumbnail(id, px);
        }
        let Some(display) = display_source(&located.dir) else {
            return self.thumbnail(id, px);
        };
        let mtime = mtime_ms(&display);
        let key = if located.row.sha256.trim().is_empty() {
            format!("vid-{id}")
        } else {
            located.row.sha256.clone()
        };
        match thumb::ensure_card_cover(&self.root, &display, &key, mtime) {
            Ok(path) => Ok(path),
            Err(_) => self.thumbnail(id, px),
        }
    }

    fn quiet_thumbnail(&self, source: &Path, px: u32) -> Result<PathBuf> {
        if !source.is_file() {
            return Err(CoreError::NotFound(format!(
                "Quiet 图片不存在：{}",
                source.display()
            )));
        }
        let mtime = mtime_ms(source);
        let key = crate::quiet_gallery::thumbnail_key(source);
        thumb::ensure(&self.root, source, &key, mtime, px)
    }

    fn preview_path(&self, id: &ItemId) -> Result<PathBuf> {
        let located = self.locate(id)?;
        display_source(&located.dir)
            .ok_or_else(|| CoreError::Corrupt(format!("条目 {id} 缺少图片")))
    }

    fn original_path(&self, id: &ItemId) -> Result<PathBuf> {
        let located = self.locate(id)?;
        let item = read_item_json(&located.dir)?;
        // 视频条目优先返回已下载的视频文件（「用系统播放器打开」的入口）。
        if item.kind == ItemKind::Video
            && let Some(relative) = &item.video_file
        {
            let path = located.dir.join(relative);
            if path.is_file() {
                return Ok(path);
            }
        }
        if let Some(path) = source_image(&located.dir) {
            return Ok(path);
        }
        if item.kind == ItemKind::Article {
            let markdown = located.dir.join("files").join("content.md");
            if markdown.is_file() {
                return Ok(markdown);
            }
        }
        Err(CoreError::Corrupt(format!("条目 {id} 缺少原图或正文")))
    }

    fn cloud_sync_status(&self) -> Result<CloudSyncStatus> {
        if self.read_only {
            return Ok(CloudSyncStatus::default());
        }
        cloud_sync_app_status(self)
    }

    fn cloud_sync_test(&self, target: &CloudSyncTarget) -> Result<()> {
        if self.read_only {
            return Err(CoreError::Unsupported(
                "只读资料库不能配置云同步".to_string(),
            ));
        }
        match target.provider {
            CloudSyncProvider::WebDav => build_webdav_base_storage(target)?.test_connection(),
            CloudSyncProvider::S3 => build_cloud_sync_storage(target)?.test_connection(),
        }
    }

    fn cloud_sync_inspect(&self, target: &CloudSyncTarget) -> Result<CloudSyncTargetInspection> {
        if self.read_only {
            return Err(CoreError::Unsupported(
                "只读资料库不能检查云端图库".to_string(),
            ));
        }
        let storage = build_cloud_sync_storage(target)?;
        inspect_cloud_target(&storage)
    }

    fn cloud_sync_list_libraries(
        &self,
        target: &CloudSyncTarget,
        scope: &str,
        cancel: &std::sync::Arc<AtomicBool>,
    ) -> Result<CloudSyncLibraryList> {
        if self.read_only {
            return Err(CoreError::Unsupported(
                "只读资料库不能检查云端图库".to_string(),
            ));
        }
        match target.provider {
            CloudSyncProvider::WebDav => {
                let storage = build_webdav_base_storage(target)?.for_probe(cancel.clone());
                storage.discover_libraries()
            }
            CloudSyncProvider::S3 => {
                let storage = S3Storage::for_discovery(target, scope, cancel.clone())?;
                storage.discover_libraries()
            }
        }
    }

    fn cloud_sync_local_summary(&self) -> Result<CloudSyncLocalSummary> {
        if self.read_only {
            return Ok(CloudSyncLocalSummary::default());
        }
        let scanned = crate::index::scan(self.root());
        if scanned.failed > 0 {
            return Err(CoreError::Corrupt(format!(
                "读取本机图库摘要时发现 {} 个条目无法读取",
                scanned.failed
            )));
        }
        let mut active_items = 0usize;
        let mut trashed_items = 0usize;
        for entry in scanned.items {
            if entry.item.deleted_at.is_some() || entry.trashed {
                trashed_items += 1;
            } else {
                active_items += 1;
            }
        }
        Ok(CloudSyncLocalSummary {
            active_items,
            trashed_items,
            has_config: !self.library_config_is_empty()?,
        })
    }

    fn cloud_sync_pending_items(&self, limit: usize) -> Result<CloudSyncPendingList> {
        if self.read_only {
            return Ok(CloudSyncPendingList::default());
        }
        read_cloud_pending_list(self, limit.clamp(1, 200))
    }

    fn cloud_sync_probe(&self, target: &CloudSyncTarget, cancel: &std::sync::Arc<AtomicBool>) -> Result<bool> {
        if self.read_only || !crate::sync::enabled(self) {
            return Ok(false);
        }
        check_cloud_sync_cancel(cancel)?;
        let status = self.sync_status()?;
        if status.inflight_seq.is_some() || status.pending_changes > status.blocked_changes {
            return Ok(true);
        }
        let storage = build_cloud_sync_storage(target)?.for_probe(cancel.clone());
        self.sync_has_remote_changes(&CanceledStorage {
            inner: &storage,
            cancel,
        })
    }

    fn cloud_sync_run(
        &self,
        target: &CloudSyncTarget,
        action: CloudSyncAction,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(CloudSyncProgress),
    ) -> Result<CloudSyncSummary> {
        self.cloud_sync_run_expected_library(target, action, None, cancel, progress)
    }

    fn cloud_sync_run_expected_library(
        &self,
        target: &CloudSyncTarget,
        action: CloudSyncAction,
        expected_library_id: Option<&str>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(CloudSyncProgress),
    ) -> Result<CloudSyncSummary> {
        if self.read_only {
            return Err(CoreError::Unsupported(
                "只读资料库不能启用或执行云同步".to_string(),
            ));
        }
        check_cloud_sync_cancel(cancel)?;
        let storage = build_cloud_sync_storage(target)?;
        if action == CloudSyncAction::Create {
            prepare_cloud_create_target(&storage)?;
        }
        let guarded = CanceledStorage {
            inner: &storage,
            cancel,
        };
        self.cloud_sync_run_with_storage_expected(
            &guarded,
            action,
            expected_library_id,
            cancel,
            progress,
        )
    }

    fn cloud_sync_conflicts(&self) -> Result<Vec<CloudSyncConflict>> {
        if self.read_only {
            return Ok(Vec::new());
        }
        read_local_sync_conflicts(self)
    }

    fn cloud_sync_resolve_title(&self, item_id: &ItemId, title: &str) -> Result<Item> {
        if self.read_only {
            return Err(CoreError::Unsupported(
                "只读资料库不能修改同步冲突".to_string(),
            ));
        }
        let conflicts = self.cloud_sync_conflicts()?;
        let Some(conflict) = conflicts
            .iter()
            .find(|conflict| conflict.kind == CloudSyncConflictKind::Title && conflict.item_id == *item_id)
        else {
            return Err(CoreError::NotFound(
                "当前条目没有待处理的标题冲突".to_string(),
            ));
        };
        if !conflict.original_titles.iter().any(|original| original == title) {
            return Err(CoreError::Unsupported(
                "只能采用冲突原稿中列出的标题".to_string(),
            ));
        }
        let patch = Patch {
            title: Some(title.to_string()),
            ..Patch::default()
        };
        Backend::patch(self, item_id, &patch)
    }

    fn cloud_sync_merge_preview(
        &self,
        target: &CloudSyncTarget,
        dest_root: &std::path::Path,
        dest_name: &str,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(CloudSyncMergeProgress),
    ) -> Result<CloudSyncMergePreview> {
        self.cloud_sync_merge_preview_expected_library(
            target, dest_root, dest_name, None, cancel, progress,
        )
    }

    fn cloud_sync_merge_preview_expected_library(
        &self,
        target: &CloudSyncTarget,
        dest_root: &std::path::Path,
        dest_name: &str,
        expected_library_id: Option<&str>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(CloudSyncMergeProgress),
    ) -> Result<CloudSyncMergePreview> {
        if self.read_only {
            return Err(CoreError::Unsupported(
                "只读资料库不能合并到云端图库".to_string(),
            ));
        }
        let storage = build_cloud_sync_storage(target)?;
        self.cloud_sync_merge_preview_with_storage_expected(
            &storage,
            dest_root,
            dest_name,
            expected_library_id,
            cancel,
            progress,
        )
    }

    fn cloud_sync_merge_apply(
        &self,
        dest_root: &std::path::Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(CloudSyncMergeProgress),
    ) -> Result<CloudSyncMergeResult> {
        if self.read_only {
            return Err(CoreError::Unsupported(
                "只读资料库不能合并到云端图库".to_string(),
            ));
        }
        crate::sync::merge_join::merge_apply(self, dest_root, cancel, progress)
    }

    fn rescan(&self, progress: &mut dyn FnMut(ImportProgress)) -> Result<()> {
        let guard = self.write_guard()?;
        let scanned = index::scan(&self.root);
        ensure_no_future_item_schema(&self.root, scanned.failed)?;
        let failed = scanned.failed;
        let mut events = Vec::new();
        let insert_failed = self.db()?.rebuild(&scanned, false, &mut |done, total, current| {
            events.push(ImportProgress {
                done,
                total: total + failed,
                current: current.to_string(),
                duplicates: 0,
                failed,
            });
        })?;
        drop(guard);
        for event in events {
            progress(event);
        }
        if insert_failed > 0 {
            progress(ImportProgress {
                done: scanned.items.len(),
                total: scanned.items.len() + failed,
                current: "索引重建完成".to_string(),
                duplicates: 0,
                failed: failed + insert_failed,
            });
        }
        Ok(())
    }
}

const MAX_CLOUD_SYNC_PUSH_BATCHES: usize = 10_000;

pub(crate) enum CloudSyncStorage {
    WebDav(WebDavStorage),
    S3(S3Storage),
}

impl CloudSyncStorage {
    fn for_probe(self, cancel: std::sync::Arc<AtomicBool>) -> Self {
        match self {
            Self::WebDav(storage) => Self::WebDav(storage.for_probe(cancel)),
            Self::S3(storage) => Self::S3(storage.for_probe(cancel)),
        }
    }

    fn test_connection(&self) -> Result<()> {
        match self {
            Self::WebDav(storage) => storage.test_connection(),
            Self::S3(storage) => storage.test_connection(),
        }
    }

    fn inspect_directory(&self) -> Result<CloudSyncDirectoryState> {
        match self {
            Self::WebDav(storage) => match storage.inspect_base_collection()? {
                crate::sync::webdav::WebDavDirectoryState::Missing => {
                    Ok(CloudSyncDirectoryState::Missing)
                }
                crate::sync::webdav::WebDavDirectoryState::Empty => {
                    Ok(CloudSyncDirectoryState::Empty)
                }
                crate::sync::webdav::WebDavDirectoryState::NonEmpty
                | crate::sync::webdav::WebDavDirectoryState::File => {
                    Ok(CloudSyncDirectoryState::Occupied)
                }
            },
            Self::S3(storage) => match storage.inspect_prefix()? {
                crate::sync::s3::S3DirectoryState::Empty => {
                    Ok(CloudSyncDirectoryState::Missing)
                }
                crate::sync::s3::S3DirectoryState::NonEmpty => {
                    Ok(CloudSyncDirectoryState::Occupied)
                }
            },
        }
    }

    fn create_webdav_directory_if_missing(&self) -> Result<bool> {
        match self {
            Self::WebDav(storage) => storage.create_base_collection(),
            Self::S3(_) => Ok(true),
        }
    }
}

fn read_catalog_counts(
    storage: &dyn SyncStorage,
    expected_library_id: &str,
) -> Option<(usize, usize)> {
    crate::sync::catalog_remote_counts(storage, expected_library_id)
}

fn inspect_cloud_target(storage: &CloudSyncStorage) -> Result<CloudSyncTargetInspection> {
    if let Some(bytes) = storage.get("library.json")? {
        let header: RemoteLibrary = serde_json::from_slice(&bytes)
            .map_err(|error| CoreError::Corrupt(format!("远端库头损坏：{error}")))?;
        if header.protocol > SYNC_PROTOCOL_LATEST {
            return Err(CoreError::Unsupported(format!(
                "远端协议版本过高：{}（本机支持 {}..={}）",
                header.protocol, SYNC_PROTOCOL, SYNC_PROTOCOL_LATEST
            )));
        }
        if header.protocol != SYNC_PROTOCOL {
            return Err(CoreError::Unsupported(format!(
                "远端图库协议版本 {} 与本机图库版本 {} 不一致，不能加入或覆盖；旧格式云库不自动迁移",
                header.protocol, SYNC_PROTOCOL
            )));
        }
        crate::sync::validate_library_id(&header.library_id)?;
        let (active_items, trashed_items) =
            match read_catalog_counts(storage, &header.library_id) {
                Some((live, trashed)) => (Some(live), Some(trashed)),
                None => (None, None),
            };
        return Ok(CloudSyncTargetInspection {
            directory: CloudSyncDirectoryState::LibraryExists,
            library_id: Some(header.library_id),
            active_items,
            trashed_items,
        });
    }
    let directory = storage.inspect_directory()?;
    Ok(CloudSyncTargetInspection {
        directory,
        library_id: None,
        active_items: None,
        trashed_items: None,
    })
}

fn prepare_cloud_create_target(storage: &CloudSyncStorage) -> Result<()> {
    match inspect_cloud_target(storage)? {
        CloudSyncTargetInspection {
            directory: CloudSyncDirectoryState::LibraryExists,
            ..
        } => Err(CoreError::Unsupported(
            "目标目录已有云端图库，请更换独立目录；不会覆盖已有图库".to_string(),
        )),
        CloudSyncTargetInspection {
            directory: CloudSyncDirectoryState::Occupied,
            ..
        } => Err(CoreError::Unsupported(
            "目标目录/前缀已有文件或其他内容占用，请更换独立目录".to_string(),
        )),
        CloudSyncTargetInspection {
            directory: CloudSyncDirectoryState::Empty,
            ..
        } => Ok(()),
        CloudSyncTargetInspection {
            directory: CloudSyncDirectoryState::Missing,
            ..
        } => match storage {
            CloudSyncStorage::S3(_) => Ok(()),
            CloudSyncStorage::WebDav(_) => {
                let created = storage.create_webdav_directory_if_missing()?;
                if !created {
                    return Err(CoreError::Unsupported(
                        "目标目录已存在，无法确认可安全新建，请重新检查或更换独立目录".to_string(),
                    ));
                }
                match inspect_cloud_target(storage)?.directory {
                    CloudSyncDirectoryState::Empty => Ok(()),
                    CloudSyncDirectoryState::LibraryExists => Err(CoreError::Unsupported(
                        "目录在创建期间出现云端图库，请更换独立目录".to_string(),
                    )),
                    CloudSyncDirectoryState::Occupied => Err(CoreError::Unsupported(
                        "目录创建后检测到已存在文件占用，请更换独立目录".to_string(),
                    )),
                    CloudSyncDirectoryState::Missing => Err(CoreError::Unsupported(
                        "目录创建后仍无法读取，请检查服务地址或目录权限".to_string(),
                    )),
                }
            }
        },
    }
}

fn cloud_sync_app_status(ff: &Fullfold) -> Result<CloudSyncStatus> {
    let mut status = ff.sync_status()?;
    if status.enabled {
        let store = crate::sync::open_existing_store(ff, &ff.info().id)?;
        status.pending_changes = status
            .pending_changes
            .saturating_add(store.inflight_change_count()?);
    }
    Ok(cloud_sync_status_from(status))
}

fn read_cloud_pending_list(ff: &Fullfold, limit: usize) -> Result<CloudSyncPendingList> {
    let library_id = ff.info().id;
    if !crate::sync::enabled(ff) {
        return Ok(CloudSyncPendingList::default());
    }
    let store = crate::sync::open_existing_store(ff, &library_id)?;
    let status = store.status()?;
    let inflight_changes = store
        .get_inflight()?
        .map(|inflight| inflight.batch.changes)
        .unwrap_or_default();
    let inflight_count = inflight_changes.len();
    let mut entries: Vec<CloudSyncPendingItem> = Vec::new();
    let blocked_entries = store.blocked_entries()?;
    let blocked_count = blocked_entries.len();
    // 被隔离（超预算/校验失败）的条目优先返回，保证首屏有限条数能看到原因。
    for (item_id, reason) in blocked_entries {
        if entries.len() >= limit {
            break;
        }
        let (title, kind) = match store.get_pending(&item_id)? {
            Some(change) => cloud_pending_item_label(ff, &item_id, &change.body),
            None => (
                cloud_pending_fallback_label(&item_id),
                cloud_pending_kind_for(ff, &item_id),
            ),
        };
        entries.push(CloudSyncPendingItem {
            item_id,
            title,
            kind,
            state: CloudSyncPendingState::Blocked,
            reason: Some(reason),
        });
    }
    // 上次上传失败保留的 inflight 批次已从 pending 表移出，仍属于未上传改动。
    // 若同一条目在失败后再次编辑，pending 表中的新版本会继续单独列出，两者都计入总数。
    for change in &inflight_changes {
        if entries.len() >= limit {
            break;
        }
        let (title, kind) = cloud_pending_item_label(ff, &change.item_id, &change.body);
        entries.push(CloudSyncPendingItem {
            item_id: change.item_id.clone(),
            title,
            kind,
            state: CloudSyncPendingState::Pending,
            reason: None,
        });
    }
    if entries.len() < limit {
        let remaining = limit - entries.len();
        for (item_id, change) in store.list_pending(remaining)? {
            let (title, kind) = cloud_pending_item_label(ff, &item_id, &change.body);
            entries.push(CloudSyncPendingItem {
                item_id,
                title,
                kind,
                state: CloudSyncPendingState::Pending,
                reason: None,
            });
        }
    }
    Ok(CloudSyncPendingList {
        total: status
            .pending_changes
            .saturating_add(inflight_count)
            .max(blocked_count),
        blocked: status.blocked_changes.max(blocked_count),
        entries,
    })
}

fn cloud_pending_fallback_label(item_id: &str) -> String {
    if item_id == crate::sync::PURGE_ITEM_ID {
        "清空回收站操作".to_string()
    } else if item_id == crate::sync::LIBRARY_ITEM_ID {
        "图库结构（文件夹与标签）".to_string()
    } else {
        "待上传条目".to_string()
    }
}

fn cloud_pending_kind_for(ff: &Fullfold, item_id: &str) -> CloudSyncPendingKind {
    if item_id == crate::sync::PURGE_ITEM_ID {
        return CloudSyncPendingKind::Purge;
    }
    if item_id == crate::sync::LIBRARY_ITEM_ID {
        return CloudSyncPendingKind::Library;
    }
    ff.locate(item_id)
        .ok()
        .and_then(|located| crate::model::read_item_json(&located.dir).ok())
        .map(|item| match item.kind {
            crate::api::ItemKind::Article => CloudSyncPendingKind::Article,
            crate::api::ItemKind::Image => CloudSyncPendingKind::Image,
            crate::api::ItemKind::Video => CloudSyncPendingKind::Video,
        })
        .unwrap_or(CloudSyncPendingKind::Unknown)
}

fn sanitize_pending_title(raw: &str, fallback: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars().take(160) {
        if ch.is_control() {
            if matches!(ch, '\n' | '\r' | '\t') {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }
    let cleaned = out.trim().to_string();
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned
    }
}

fn cloud_pending_item_label(
    ff: &Fullfold,
    item_id: &str,
    body: &crate::sync::ChangeBody,
) -> (String, CloudSyncPendingKind) {
    match body {
        crate::sync::ChangeBody::Library { .. } => (
            "图库结构（文件夹与标签）".to_string(),
            CloudSyncPendingKind::Library,
        ),
        crate::sync::ChangeBody::Purge { .. } => (
            "清空回收站操作".to_string(),
            CloudSyncPendingKind::Purge,
        ),
        crate::sync::ChangeBody::Create { item, .. } => {
            let title = sanitize_pending_title(
                item.get("title")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(""),
                "未命名条目",
            );
            let kind = match item.get("kind").and_then(serde_json::Value::as_str) {
                Some("article") => CloudSyncPendingKind::Article,
                Some("video") => CloudSyncPendingKind::Video,
                Some("image") => CloudSyncPendingKind::Image,
                _ => CloudSyncPendingKind::Unknown,
            };
            (title, kind)
        }
        crate::sync::ChangeBody::Update { .. } => {
            let title = ff
                .locate(item_id)
                .ok()
                .and_then(|located| crate::model::read_item_json(&located.dir).ok())
                .map(|item| sanitize_pending_title(&item.title, "待上传条目"))
                .unwrap_or_else(|| "待上传条目".to_string());
            (title, cloud_pending_kind_for(ff, item_id))
        }
    }
}

impl SyncStorage for CloudSyncStorage {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        match self {
            Self::WebDav(storage) => storage.get(key),
            Self::S3(storage) => storage.get(key),
        }
    }

    fn get_bounded(
        &self,
        key: &str,
        max_bytes: u64,
    ) -> Result<crate::sync::BoundedObject> {
        match self {
            Self::WebDav(storage) => storage.get_bounded(key, max_bytes),
            Self::S3(storage) => storage.get_bounded(key, max_bytes),
        }
    }

    fn get_bounded_accounted(
        &self,
        key: &str,
        max_bytes: u64,
    ) -> Result<crate::sync::BoundedRead> {
        match self {
            Self::WebDav(storage) => storage.get_bounded_accounted(key, max_bytes),
            Self::S3(storage) => storage.get_bounded_accounted(key, max_bytes),
        }
    }

    fn get_bounded_with_usage(
        &self,
        key: &str,
        max_bytes: u64,
    ) -> crate::sync::BoundedAttempt {
        match self {
            Self::WebDav(storage) => storage.get_bounded_with_usage(key, max_bytes),
            Self::S3(storage) => storage.get_bounded_with_usage(key, max_bytes),
        }
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        match self {
            Self::WebDav(storage) => storage.put(key, bytes),
            Self::S3(storage) => storage.put(key, bytes),
        }
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        match self {
            Self::WebDav(storage) => storage.list(prefix),
            Self::S3(storage) => storage.list(prefix),
        }
    }

    fn get_with_version(&self, key: &str) -> Result<Option<crate::sync::VersionedBytes>> {
        match self {
            Self::WebDav(storage) => storage.get_with_version(key),
            Self::S3(storage) => storage.get_with_version(key),
        }
    }

    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> Result<crate::sync::ConditionalPut> {
        match self {
            Self::WebDav(storage) => storage.put_if_version(key, bytes, expected_version),
            Self::S3(storage) => storage.put_if_version(key, bytes, expected_version),
        }
    }
}

fn build_webdav_base_storage(target: &CloudSyncTarget) -> Result<WebDavStorage> {
    WebDavStorage::new(
        &target.endpoint,
        target.username.clone(),
        target.secret.clone(),
    )
}

pub(crate) fn build_cloud_sync_storage(target: &CloudSyncTarget) -> Result<CloudSyncStorage> {
    match target.provider {
        CloudSyncProvider::WebDav => {
            let endpoint = if target.prefix.trim().is_empty() {
                target.endpoint.clone()
            } else {
                crate::sync::webdav::webdav_directory_endpoint(&target.endpoint, &target.prefix)?
            };
            WebDavStorage::new(&endpoint, target.username.clone(), target.secret.clone())
                .map(CloudSyncStorage::WebDav)
        }
        CloudSyncProvider::S3 => {
            let region = target.region.trim();
            let mut config = S3Config::new(
                &target.endpoint,
                &target.bucket,
                if region.is_empty() { "auto" } else { region },
                &target.username,
                &target.secret,
            );
            let prefix = target.prefix.trim();
            if !prefix.is_empty() {
                config = config.with_prefix(prefix);
            }
            if let Some(style) = target.path_style {
                config = config.with_path_style(style);
            }
            if let Some(token) = target
                .session_token
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                config = config.with_session_token(token);
            }
            S3Storage::new(config).map(CloudSyncStorage::S3)
        }
    }
}

pub(crate) struct CanceledStorage<'a> {
    pub(crate) inner: &'a dyn SyncStorage,
    pub(crate) cancel: &'a AtomicBool,
}

impl CanceledStorage<'_> {
    fn finish_request<T>(&self, result: Result<T>) -> Result<T> {
        // 已收到的限流截止时间也约束接替该请求的操作，包括手动抢先同步。
        if result.as_ref().is_err_and(|error| error.cloud_sync_retry_after().is_some()) {
            return result;
        }
        check_cloud_sync_cancel(self.cancel)?;
        result
    }
}

fn check_cloud_sync_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::SeqCst) {
        Err(CoreError::Canceled)
    } else {
        Ok(())
    }
}

impl SyncStorage for CanceledStorage<'_> {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        check_cloud_sync_cancel(self.cancel)?;
        self.finish_request(self.inner.get(key))
    }

    fn get_bounded(
        &self,
        key: &str,
        max_bytes: u64,
    ) -> Result<crate::sync::BoundedObject> {
        check_cloud_sync_cancel(self.cancel)?;
        self.finish_request(self.inner.get_bounded(key, max_bytes))
    }

    fn get_bounded_accounted(
        &self,
        key: &str,
        max_bytes: u64,
    ) -> Result<crate::sync::BoundedRead> {
        check_cloud_sync_cancel(self.cancel)?;
        self.finish_request(self.inner.get_bounded_accounted(key, max_bytes))
    }

    fn get_bounded_with_usage(
        &self,
        key: &str,
        max_bytes: u64,
    ) -> crate::sync::BoundedAttempt {
        if let Err(canceled) = check_cloud_sync_cancel(self.cancel) {
            return crate::sync::BoundedAttempt {
                outcome: Err(canceled),
                bytes_read: 0,
            };
        }
        let attempt = self.inner.get_bounded_with_usage(key, max_bytes);
        if attempt
            .outcome
            .as_ref()
            .is_err_and(|error| error.cloud_sync_retry_after().is_some())
        {
            return attempt;
        }
        if let Err(canceled) = check_cloud_sync_cancel(self.cancel) {
            return crate::sync::BoundedAttempt {
                outcome: Err(canceled),
                bytes_read: attempt.bytes_read,
            };
        }
        attempt
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        check_cloud_sync_cancel(self.cancel)?;
        self.finish_request(self.inner.put(key, bytes))
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>> {
        check_cloud_sync_cancel(self.cancel)?;
        self.finish_request(self.inner.list(prefix))
    }

    fn get_with_version(&self, key: &str) -> Result<Option<crate::sync::VersionedBytes>> {
        check_cloud_sync_cancel(self.cancel)?;
        self.finish_request(self.inner.get_with_version(key))
    }

    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> Result<crate::sync::ConditionalPut> {
        check_cloud_sync_cancel(self.cancel)?;
        self.finish_request(self.inner.put_if_version(key, bytes, expected_version))
    }
}

fn cloud_sync_status_from(status: crate::sync::SyncStatus) -> CloudSyncStatus {
    CloudSyncStatus {
        enabled: status.enabled,
        library_id: status.library_id,
        device_id: status.device_id,
        pending_changes: status.pending_changes,
        blocked_changes: status.blocked_changes,
        inflight_seq: status.inflight_seq,
        next_batch_seq: status.next_batch_seq,
    }
}

fn accumulate_push_report(summary: &mut CloudSyncSummary, report: &crate::sync::PushReport) {
    summary.pushed_batches += usize::from(report.seq.is_some());
    summary.pushed_changes += report.changes;
    summary.uploaded_attachments += report.attachments_uploaded;
    summary.blocked_changes = report.blocked_changes;
}

fn preflight_create_remote(storage: &dyn SyncStorage, _library_id: &str) -> Result<()> {
    if let Some(bytes) = storage.get("library.json")? {
        let header: RemoteLibrary = serde_json::from_slice(&bytes)
            .map_err(|error| CoreError::Corrupt(format!("远端库头损坏：{error}")))?;
        if header.protocol > SYNC_PROTOCOL_LATEST {
            return Err(CoreError::Unsupported(format!(
                "远端协议版本过高：{}（本机支持 {}..={}）",
                header.protocol, SYNC_PROTOCOL, SYNC_PROTOCOL_LATEST
            )));
        }
        if header.protocol != SYNC_PROTOCOL {
            return Err(CoreError::Unsupported(format!(
                "远端图库协议版本 {} 与本机图库版本 {} 不一致，已拒绝覆盖；旧格式云库不自动迁移",
                header.protocol, SYNC_PROTOCOL
            )));
        }
        crate::sync::validate_library_id(&header.library_id)?;
        return Err(CoreError::Unsupported(
            "目标目录已有云端图库，请更换独立目录；不会覆盖已有图库".to_string(),
        ));
    }
    if !storage.list("")?.is_empty() {
        return Err(CoreError::Unsupported(
            "目标目录/前缀已有文件或其他内容占用，请更换独立目录".to_string(),
        ));
    }
    Ok(())
}

fn blocked_only_sync_error(fullfold: &Fullfold, error: &CoreError) -> Result<Option<usize>> {
    if !matches!(error, CoreError::Unsupported(_)) || !error.to_string().contains("隔离") {
        return Ok(None);
    }
    let status = fullfold.sync_status()?;
    if status.enabled
        && status.blocked_changes > 0
        && status.blocked_changes == status.pending_changes
        && status.inflight_seq.is_none()
    {
        Ok(Some(status.blocked_changes))
    } else {
        Ok(None)
    }
}

#[cfg(test)]
thread_local! {
    static SYNC_CONFLICT_ITEM_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SYNC_CONFLICT_ATTACHMENT_CHECKS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn reset_sync_conflict_read_probe() {
    SYNC_CONFLICT_ITEM_READS.with(|count| count.set(0));
    SYNC_CONFLICT_ATTACHMENT_CHECKS.with(|count| count.set(0));
}

#[cfg(test)]
fn sync_conflict_read_probe() -> (usize, usize) {
    (
        SYNC_CONFLICT_ITEM_READS.with(std::cell::Cell::get),
        SYNC_CONFLICT_ATTACHMENT_CHECKS.with(std::cell::Cell::get),
    )
}

fn read_conflict_candidate_item(item_dir: &Path) -> Result<ItemJson> {
    #[cfg(test)]
    SYNC_CONFLICT_ITEM_READS.with(|count| count.set(count.get() + 1));
    read_item_json(item_dir)
}

fn bounded_conflict_attachment(item_dir: &Path, rel: &str) -> Option<(PathBuf, u64)> {
    #[cfg(test)]
    SYNC_CONFLICT_ATTACHMENT_CHECKS.with(|count| count.set(count.get() + 1));
    if crate::sync::validate_attachment_path(rel).is_err() {
        return None;
    }
    if !rel
        .rsplit('/')
        .next()
        .is_some_and(|name| name.starts_with("conflict-"))
    {
        return None;
    }
    if fs::symlink_metadata(item_dir)
        .ok()
        .is_none_or(|meta| meta.file_type().is_symlink() || !meta.is_dir())
    {
        return None;
    }
    let mut current = item_dir.to_path_buf();
    let parts: Vec<&str> = rel.split('/').collect();
    let mut bytes = 0u64;
    for (index, part) in parts.iter().enumerate() {
        current.push(part);
        let meta = fs::symlink_metadata(&current).ok()?;
        if meta.file_type().is_symlink() {
            return None;
        }
        if index + 1 == parts.len() {
            if !meta.file_type().is_file() {
                return None;
            }
            bytes = meta.len();
        } else if !meta.is_dir() {
            return None;
        }
    }
    let canonical_dir = fs::canonicalize(item_dir).ok()?;
    let canonical_file = fs::canonicalize(&current).ok()?;
    if canonical_file == canonical_dir || !canonical_file.starts_with(&canonical_dir) {
        return None;
    }
    Some((current, bytes))
}

fn read_local_sync_conflicts(fullfold: &Fullfold) -> Result<Vec<CloudSyncConflict>> {
    let library_id = fullfold.info().id;
    let candidates = crate::sync::read_conflict_candidates(fullfold.meta_path(), &library_id)?;
    let mut title_candidates: BTreeMap<String, crate::sync::TitleConflictCandidate> =
        BTreeMap::new();
    let mut attachment_candidates: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut item_ids = std::collections::BTreeSet::new();
    for candidate in candidates.titles {
        item_ids.insert(candidate.item_id.clone());
        title_candidates.insert(candidate.item_id.clone(), candidate);
    }
    for candidate in candidates.attachments {
        item_ids.insert(candidate.item_id.clone());
        attachment_candidates
            .entry(candidate.item_id)
            .or_default()
            .push(candidate.relative_path);
    }

    let mut conflicts = Vec::new();
    for item_id in item_ids {
        let Ok(located) = fullfold.locate(&item_id) else {
            continue;
        };
        let Ok(item) = read_conflict_candidate_item(&located.dir) else {
            continue;
        };
        if let Some(candidate) = title_candidates.get(&item_id) {
            let originals = if let Some(title) = &candidate.pending_title
                && *title == item.title
                && !candidate.pending_originals.is_empty()
            {
                Some(candidate.pending_originals.clone())
            } else if let Some(title) = &candidate.baseline_title
                && item.title == *title
                && !candidate.baseline_originals.is_empty()
            {
                Some(candidate.baseline_originals.clone())
            } else {
                None
            };
            if let Some(originals) = originals {
                conflicts.push(CloudSyncConflict {
                    id: format!("title:{item_id}"),
                    item_id: item_id.clone(),
                    item_title: item.title.clone(),
                    kind: CloudSyncConflictKind::Title,
                    current_title: Some(item.title.clone()),
                    original_titles: originals,
                    relative_path: None,
                    file_path: None,
                    bytes: 0,
                });
            }
        }
        if let Some(paths) = attachment_candidates.get(&item_id) {
            for relative_path in paths {
                let Some((file_path, bytes)) =
                    bounded_conflict_attachment(&located.dir, relative_path)
                else {
                    continue;
                };
                conflicts.push(CloudSyncConflict {
                    id: format!("attachment:{item_id}:{relative_path}"),
                    item_id: item_id.clone(),
                    item_title: item.title.clone(),
                    kind: CloudSyncConflictKind::Attachment,
                    current_title: None,
                    original_titles: Vec::new(),
                    relative_path: Some(relative_path.clone()),
                    file_path: Some(file_path),
                    bytes,
                });
            }
        }
    }
    conflicts.sort_by(|left, right| {
        left.item_id
            .cmp(&right.item_id)
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(conflicts)
}

enum Work {
    File(PathBuf),
    FileWithTags { path: PathBuf, tags: Vec<String> },
    Bytes { bytes: Vec<u8>, filename: String },
    LocalVideo {
        path: PathBuf,
        filename: String,
        poster: Option<PathBuf>,
        duration_ms: u64,
        width: u32,
        height: u32,
    },
    WithSourcePath {
        inner: Box<Work>,
        source_path: String,
    },
    /// 图片导入源 + 伴生短视频：同一条素材落盘为实况照片。
    WithLiveVideo {
        inner: Box<Work>,
        video_path: PathBuf,
        video_filename: String,
    },
}

impl Work {
    fn name(&self) -> String {
        match self {
            Work::File(path) | Work::FileWithTags { path, .. } => path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("文件")
                .to_string(),
            Work::Bytes { filename, .. } => {
                if filename.is_empty() {
                    "粘贴的图片".to_string()
                } else {
                    filename.clone()
                }
            }
            Work::LocalVideo { filename, path, .. } => {
                if filename.trim().is_empty() {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("视频")
                        .to_string()
                } else {
                    filename.clone()
                }
            }
            Work::WithSourcePath { inner, .. } | Work::WithLiveVideo { inner, .. } => inner.name(),
        }
    }

    /// 伴生视频兜底信息：图片导入失败时仍把伴生视频作为普通视频保留，绝不丢用户文件。
    fn live_video_fallback(&self) -> Option<(PathBuf, String)> {
        match self {
            Work::WithLiveVideo { inner, video_path, video_filename } => {
                if matches!(inner.as_ref(), Work::LocalVideo { .. }) {
                    None
                } else {
                    Some((video_path.clone(), video_filename.clone()))
                }
            }
            Work::WithSourcePath { inner, .. } => inner.live_video_fallback(),
            _ => None,
        }
    }
}

/// 把导入来源展开成后台工作项；支持 `WithSourcePath` / `WithLiveVideo` 任意嵌套。
fn push_import_source(
    source: ImportSource,
    work: &mut Vec<Work>,
    failed: &mut Vec<(String, String)>,
) {
    let start = work.len();
    match source {
        ImportSource::Paths(paths) => {
            for path in paths {
                if path.is_dir() {
                    collect_dir(&path, work, failed);
                } else if path.is_file() {
                    work.push(Work::File(path));
                } else {
                    failed.push((path.display().to_string(), "路径不存在".to_string()));
                }
            }
        }
        ImportSource::TaggedPath { path, tags } => {
            if path.is_file() {
                work.push(Work::FileWithTags { path, tags });
            } else {
                failed.push((path.display().to_string(), "路径不存在".to_string()));
            }
        }
        ImportSource::Bytes { bytes, filename } => {
            work.push(Work::Bytes { bytes, filename });
        }
        ImportSource::LocalVideo {
            path,
            filename,
            poster,
            duration_ms,
            width,
            height,
        } => {
            work.push(Work::LocalVideo {
                path,
                filename,
                poster,
                duration_ms,
                width,
                height,
            });
        }
        ImportSource::WithSourcePath { inner, source_path } => {
            if matches!(inner.as_ref(), ImportSource::WithSourcePath { .. }) {
                failed.push((source_path.clone(), "不支持嵌套来源标识".to_string()));
                return;
            }
            push_import_source(*inner, work, failed);
            let trimmed = source_path.trim().to_string();
            if !trimmed.is_empty() {
                for item in work.iter_mut().skip(start) {
                    wrap_work_with_source_path(item, trimmed.clone());
                }
            }
        }
        ImportSource::WithLiveVideo { inner, video_path, video_filename } => {
            push_import_source(*inner, work, failed);
            for item in work.iter_mut().skip(start) {
                wrap_work_with_live_video(item, video_path.clone(), video_filename.clone());
            }
        }
    }
}

fn wrap_work_with_source_path(item: &mut Work, source_path: String) {
    let placeholder = Work::Bytes { bytes: Vec::new(), filename: String::new() };
    let orig = std::mem::replace(item, placeholder);
    *item = Work::WithSourcePath { inner: Box::new(orig), source_path };
}

fn wrap_work_with_live_video(item: &mut Work, video_path: PathBuf, video_filename: String) {
    let placeholder = Work::Bytes { bytes: Vec::new(), filename: String::new() };
    let orig = std::mem::replace(item, placeholder);
    *item = Work::WithLiveVideo { inner: Box::new(orig), video_path, video_filename };
}

/// 本地同 stem 图片 + `.mov` 配对为实况照片：仅在同一目录（不递归跨目录）且同名 stem 时成立。
/// 命中后保留图片工作项位置并挂上伴生视频，移除独立的 `.mov` 工作项。
fn pair_local_live_photos(work: &mut Vec<Work>) {
    let mut images: HashMap<(String, String), usize> = HashMap::new();
    let mut videos: HashMap<(String, String), usize> = HashMap::new();
    for (index, item) in work.iter().enumerate() {
        let Work::File(path) = item else {
            continue;
        };
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some((stem, ext)) = name.rsplit_once('.') else {
            continue;
        };
        let Some(parent) = path.parent().and_then(|parent| parent.to_str()) else {
            continue;
        };
        let key = (
            parent.replace('\\', "/").to_ascii_lowercase(),
            stem.to_ascii_lowercase(),
        );
        if ext.eq_ignore_ascii_case("mov") {
            videos.entry(key).or_insert(index);
        } else if fullfold_image_ext(ext) {
            images.entry(key).or_insert(index);
        }
    }
    let mut remove: Vec<usize> = Vec::new();
    for (key, image_index) in images {
        let Some(video_index) = videos.get(&key).copied() else {
            continue;
        };
        let video_filename = match &work[video_index] {
            Work::File(path) => path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("live.mov")
                .to_string(),
            _ => continue,
        };
        let video_path = match &work[video_index] {
            Work::File(path) => path.clone(),
            _ => continue,
        };
        wrap_work_with_live_video(&mut work[image_index], video_path, video_filename);
        remove.push(video_index);
    }
    remove.sort_unstable();
    remove.dedup();
    for index in remove.into_iter().rev() {
        work.remove(index);
    }
}

fn fullfold_image_ext(ext: &str) -> bool {
    let lower = ext.to_ascii_lowercase();
    is_supported_ext(&lower)
        || is_known_unsupported(&lower)
        || crate::quiet_gallery::is_image_ext(&lower)
}

enum DuplicateImageMerge {
    Applied,
    Trashed,
    Skipped,
}

enum ImportOutcome {
    Imported(ItemId),
    /// 静态图已保存，但伴生实况视频未保存：必须向调用方明确上报部分失败。
    ImportedPartial(ItemId, String),
    Duplicate,
    /// 重复静态图保留，但本次伴生视频升级失败：必须向调用方明确上报部分失败。
    DuplicatePartial(String),
}

/// 重复静态图升级为实况时的伴生视频来源（本地路径流式复制 / 捕获字节落盘）。
enum LiveUpgradeSource<'a> {
    File { path: &'a Path, ext: &'a str },
    Bytes { bytes: &'a [u8], ext: &'a str },
}

/// 本地 WithLiveVideo 伴生视频预检结果：只看元数据，不把整段视频读入内存。
struct IncomingLiveVideo {
    path: PathBuf,
    ext: String,
}

fn inspect_incoming_live_video(
    path: &Path,
    filename: &str,
) -> std::result::Result<IncomingLiveVideo, String> {
    let meta = fs::metadata(path).map_err(|_| "伴生视频文件不存在或无法读取".to_string())?;
    if !meta.is_file() {
        return Err("伴生视频路径不是文件".to_string());
    }
    let len = meta.len();
    if len == 0 {
        return Err("伴生视频为空".to_string());
    }
    if len > crate::api::MAX_LIVE_VIDEO_BYTES {
        return Err(format!(
            "伴生视频超过 {}MB 大小上限",
            crate::api::MAX_LIVE_VIDEO_BYTES / (1024 * 1024)
        ));
    }
    let ext = filename
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .filter(|ext| crate::quiet_gallery::is_video_ext(ext))
        .or_else(|| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .map(str::to_ascii_lowercase)
                .filter(|ext| crate::quiet_gallery::is_video_ext(ext))
        })
        .unwrap_or_else(|| "mov".to_string());
    Ok(IncomingLiveVideo {
        path: path.to_path_buf(),
        ext,
    })
}

/// 目录内所有普通文件的字节数之和（读不了目录按 0 计，不阻断界面）。
fn dir_size_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            total = total.saturating_add(dir_size_bytes(&entry.path()));
        } else if let Ok(meta) = entry.metadata() {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

/// 捕获时是否已归入文件夹：已归夹的条目直接落为「已整理」，不再进收件箱。
fn initial_status(folders: &[FolderId]) -> ItemStatus {
    if folders.is_empty() {
        ItemStatus::Inbox
    } else {
        ItemStatus::Filed
    }
}

impl Fullfold {
    /// 合并预览的存储注入入口（供本地目录存储隔离回归；生产由 Backend 方法构造真实存储）。
    pub fn cloud_sync_merge_preview_with_storage(
        &self,
        storage: &dyn SyncStorage,
        dest_root: &std::path::Path,
        dest_name: &str,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(CloudSyncMergeProgress),
    ) -> Result<CloudSyncMergePreview> {
        self.cloud_sync_merge_preview_with_storage_expected(
            storage, dest_root, dest_name, None, cancel, progress,
        )
    }

    /// 合并预览（可带已确认的云端图库 ID 校验）；`None` 保持旧调用语义。
    pub fn cloud_sync_merge_preview_with_storage_expected(
        &self,
        storage: &dyn SyncStorage,
        dest_root: &std::path::Path,
        dest_name: &str,
        expected_library_id: Option<&str>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(CloudSyncMergeProgress),
    ) -> Result<CloudSyncMergePreview> {
        if self.read_only {
            return Err(CoreError::Unsupported(
                "只读资料库不能合并到云端图库".to_string(),
            ));
        }
        crate::sync::merge_join::merge_preview(
            self,
            storage,
            dest_root,
            dest_name,
            expected_library_id,
            cancel,
            progress,
        )
    }

    /// 合并准备：保存目标库的文件夹/标签配置（合并后的并集结果）并生成待发图库变更。
    pub(crate) fn merge_apply_library_config(
        &self,
        folders: Vec<crate::model::FolderRecord>,
        clip_tags: Vec<String>,
        gallery_tags: Vec<String>,
        tag_styles: std::collections::BTreeMap<String, crate::icon_style::TagStyleRecord>,
    ) -> Result<()> {
        let guard = self.write_guard()?;
        self.update_library(&guard.disk, |_, next| {
            next.folders = folders;
            next.clip_tags = normalize_tags(&clip_tags);
            next.gallery_tags = normalize_tags(&gallery_tags);
            next.tag_styles = tag_styles;
            Ok(())
        })?;
        crate::sync::record_library_change(self)?;
        Ok(())
    }

    /// 合并导入完成后重建索引，使新导入条目立即可查询。
    pub(crate) fn merge_rescan(&self) -> Result<()> {
        Backend::rescan(self, &mut |_| {})
    }

    /// 云同步共享生产路径（创建/加入/先拉取再分批推送），存储可注入用于隔离回归。
    pub fn cloud_sync_run_with_storage(
        &self,
        storage: &dyn SyncStorage,
        action: CloudSyncAction,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(CloudSyncProgress),
    ) -> Result<CloudSyncSummary> {
        self.cloud_sync_run_with_storage_expected(storage, action, None, cancel, progress)
    }

    /// 云同步共享生产路径（可带已确认的云端图库 ID 校验）；`None` 保持旧调用语义。
    pub fn cloud_sync_run_with_storage_expected(
        &self,
        storage: &dyn SyncStorage,
        action: CloudSyncAction,
        expected_library_id: Option<&str>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(CloudSyncProgress),
    ) -> Result<CloudSyncSummary> {
        if self.read_only {
            return Err(CoreError::Unsupported(
                "只读资料库不能启用或执行云同步".to_string(),
            ));
        }
        check_cloud_sync_cancel(cancel)?;
        let mut progress = PushObserver::new(progress);
        progress.phase(CloudSyncProgress::Connecting);
        let mut summary = CloudSyncSummary::default();
        match action {
            CloudSyncAction::Create => {
                let library_id = self.info().id;
                if crate::sync::enabled(self) {
                    crate::sync::open_existing_store(self, &library_id)?;
                }
                preflight_create_remote(storage, &library_id)?;
                self.sync_enable_with_remote(storage, &library_id)?;
            }
            CloudSyncAction::Join => {
                let _ = self.sync_join_expected(storage, expected_library_id)?;
            }
            CloudSyncAction::SyncNow => {
                if !self.cloud_sync_status()?.enabled {
                    return Err(CoreError::Unsupported(
                        "当前图库尚未启用同步，请先创建或加入云端图库".to_string(),
                    ));
                }
            }
            CloudSyncAction::RetryBlocked => {
                if !self.cloud_sync_status()?.enabled {
                    return Err(CoreError::Unsupported(
                        "当前图库尚未启用同步，无法重试待处理变更".to_string(),
                    ));
                }
                if crate::sync::merge_join::merge_upload_active(self) {
                    // 合并库重试被隔离项前也先核对远端同 ID 碰撞，避免盲推覆盖云端新内容。
                    let _ = crate::sync::merge_join::guard_merge_upload_collisions(self, storage)?;
                }
                progress.phase(CloudSyncProgress::RetryingBlocked);
                let report = self.sync_push_observed(storage, true, &mut progress)?;
                accumulate_push_report(&mut summary, &report);
            }
        }
        check_cloud_sync_cancel(cancel)?;
        let merge_mode = crate::sync::merge_join::merge_upload_active(self);
        if merge_mode {
            // 先处理云端新批次与本机合并导入条目的同 ID 碰撞，再拉取收敛。
            let _ = crate::sync::merge_join::guard_merge_upload_collisions(self, storage)?;
        }
        progress.phase(CloudSyncProgress::Pulling);
        let pull = self.sync_pull(storage)?;
        summary.pulled_batches = pull.batches;
        summary.pulled_changes = pull.changes;
        summary.items_created = pull.items_created;
        summary.items_updated = pull.items_updated;
        summary.conflicts = pull.conflicts;
        summary.remaining_batches = pull.remaining_batches;
        summary.remaining_recovery = pull.remaining_recovery;
        if summary.remaining_batches > 0 || summary.remaining_recovery > 0 {
            summary.warnings.push(format!(
                "分批收取暂停：还有 {} 批云端变更、{} 项清空恢复待下一次同步继续",
                summary.remaining_batches, summary.remaining_recovery
            ));
        }
        let mut batch = 0usize;
        loop {
            check_cloud_sync_cancel(cancel)?;
            if merge_mode && crate::sync::merge_join::guard_merge_upload_collisions(self, storage)? {
                // 每批上传前核对云端新增批次；有变化先拉取/按同 ID 规则重编号再继续。
                check_cloud_sync_cancel(cancel)?;
                progress.phase(CloudSyncProgress::Pulling);
                let extra = self.sync_pull(storage)?;
                summary.pulled_batches += extra.batches;
                summary.pulled_changes += extra.changes;
                summary.items_created += extra.items_created;
                summary.items_updated += extra.items_updated;
                summary.conflicts += extra.conflicts;
                summary.remaining_batches = extra.remaining_batches;
                summary.remaining_recovery = extra.remaining_recovery;
            }
            match self.sync_push_observed(storage, false, &mut progress) {
                Ok(report) => {
                    accumulate_push_report(&mut summary, &report);
                    batch = batch.saturating_add(1);
                    if report.has_more_pending {
                        if batch > MAX_CLOUD_SYNC_PUSH_BATCHES {
                            return Err(CoreError::Unsupported(format!(
                                "同步批次超过上限（{MAX_CLOUD_SYNC_PUSH_BATCHES}），已停止避免忙循环"
                            )));
                        }
                        continue;
                    }
                    break;
                }
                Err(error) => {
                    if let Some(blocked) = blocked_only_sync_error(self, &error)? {
                        summary.blocked_changes = blocked;
                        summary.warnings.push(error.to_string());
                        break;
                    }
                    return Err(error);
                }
            }
        }
        progress.phase(CloudSyncProgress::CheckingStatus);
        let status = self.cloud_sync_status()?;
        summary.blocked_changes = status.blocked_changes;
        summary.status = status;
        Ok(summary)
    }


    /// 主色元数据后台回填一步：读取旧版本条目的原图 / 封面重算色板并写回 `item.json`
    /// 与派生索引。返回本批实际处理条数，0 表示已全部升级到当前版本。
    ///
    /// 定位、读取、版本判定、解码与写回全部在写锁内完成：与移入/恢复回收站严格串行，
    /// 不会把已移走目录误判为损坏并清空索引；若 `item.json` 已是当前版本而派生索引落后
    /// （版本背离），以 `item.json` 为准同步 DB 并计入本批，保证后台循环必然收敛。
    fn run_palette_backfill_step(&self, limit: usize) -> Result<usize> {
        let limit = limit.clamp(1, 64);
        let candidates = self
            .db()?
            .palette_backfill_candidates(palette::VERSION, limit)?;
        let mut processed = 0usize;
        for id in candidates {
            let _guard = self.write_guard()?;
            processed += 1;
            let Ok(located) = self.locate(&id) else {
                // 候选在入锁前被并发删除或目录已不存在：标记不可用避免反复重试。
                self.db()?.mark_palette_unavailable(&id, palette::VERSION)?;
                continue;
            };
            let dir = located.dir;
            let Ok(item) = read_item_json(&dir) else {
                self.db()?.mark_palette_unavailable(&id, palette::VERSION)?;
                continue;
            };
            if item.palette_version >= palette::VERSION {
                // DB 版本落后于 item.json：以真相源同步派生索引后结束本候选，避免空转。
                let was_dirty = self.mark_dirty()?;
                self.db()?.update_palette(&item)?;
                self.finish_mutation(was_dirty)?;
                continue;
            }
            let palette = item_palette_from_disk(&dir, &item);
            let was_dirty = self.mark_dirty()?;
            let mut latest = item;
            latest.palette = palette;
            latest.palette_version = palette::VERSION;
            write_item_json(&dir, &latest)?;
            self.db()?.update_palette(&latest)?;
            self.finish_mutation(was_dirty)?;
        }
        Ok(processed)
    }

    /// 导入主体：`cancel` 在每个文件之间检查，取消后停止处理剩余项（已导入的保留）。
    fn import_inner(
        &self,
        sources: Vec<ImportSource>,
        cancel: Option<&std::sync::atomic::AtomicBool>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<ImportReport> {
        self.ensure_writable()?;
        let mut work: Vec<Work> = Vec::new();
        let mut failed: Vec<(String, String)> = Vec::new();

        for source in sources {
            push_import_source(source, &mut work, &mut failed);
        }
        pair_local_live_photos(&mut work);

        let total = work.len();
        let mut imported = 0usize;
        let mut imported_ids: Vec<ItemId> = Vec::new();
        let mut duplicates = 0usize;
        for (index, work) in work.into_iter().enumerate() {
            if cancel.is_some_and(|flag| {
                flag.load(std::sync::atomic::Ordering::Relaxed)
            }) {
                break;
            }
            let name = work.name();
            let live_fallback = work.live_video_fallback();
            let guard = self.write_guard()?;
            let was_dirty = self.mark_dirty()?;
            match self.import_one(work) {
                Ok(ImportOutcome::Imported(id)) => {
                    imported += 1;
                    imported_ids.push(id);
                }
                Ok(ImportOutcome::ImportedPartial(id, warning)) => {
                    imported += 1;
                    imported_ids.push(id);
                    failed.push((format!("{name}（已存静态图）"), warning));
                }
                Ok(ImportOutcome::Duplicate) => duplicates += 1,
                Ok(ImportOutcome::DuplicatePartial(warning)) => {
                    duplicates += 1;
                    failed.push((format!("{name}（已存静态图）"), warning));
                }
                Err(error) => {
                    failed.push((name.clone(), reason(&error)));
                    // 实况配对图片导入失败时，伴生视频作为普通视频入库，绝不丢用户文件。
                    if let Some((video_path, video_filename)) = live_fallback {
                        if let Ok(ImportOutcome::Imported(id)) = self.import_local_video_one(
                            &video_path,
                            &video_filename,
                            None,
                            0,
                            0,
                            0,
                            None,
                        ) {
                            imported += 1;
                            imported_ids.push(id);
                        }
                    }
                }
            }
            self.finish_mutation(was_dirty)?;
            drop(guard);
            progress(ImportProgress {
                done: index + 1,
                total,
                current: name,
                duplicates,
                failed: failed.len(),
            });
        }

        Ok(ImportReport {
            imported,
            imported_ids,
            duplicates,
            failed,
        })
    }

    /// 导入本地视频文件：原件复制进 `files/original.<ext>`，成为可直接播放的视频条目。
    ///
    /// 不联网、不改动源文件；同一内容按 SHA-256 去重。封面帧可选（由调用方从 Apple 照片或
    /// 系统视频帧探测后以临时 JPEG/PNG 传入）。
    /// 命中同 SHA-256 重复条目时安全核对显式 `source_path`：
    /// 空来源安全补齐；同来源静默跳过；非空异来源明确报错绝不覆盖；回收站条目不静默修改。
    fn reconcile_duplicate_source_path(
        &self,
        existing: &ItemId,
        explicit_source_path: &str,
    ) -> Result<()> {
        let located = self.locate(existing)?;
        if located.trashed {
            return Err(CoreError::Unsupported(
                "相同文件在回收站中，未自动恢复或覆盖来源标识".to_string(),
            ));
        }
        let mut item = read_item_json(&located.dir)?;
        let cur = item.source_path.as_deref().map(str::trim).unwrap_or("");
        if cur == explicit_source_path {
            // 同源重试时同步修复可能陈旧的 SQLite 索引（例如前次 write_item_json 成功但 DB 更新失败），
            // 不重写 item.json，不改动标签或其他来源。
            self.db()?.update_fields(&item, false)?;
            return Ok(());
        }
        if !cur.is_empty() {
            return Err(CoreError::Unsupported(format!(
                "已存在相同文件但来自其他来源（{cur}），未覆盖来源标识"
            )));
        }
        item.source_path = Some(explicit_source_path.to_string());
        write_item_json(&located.dir, &item)?;
        self.db()?.update_fields(&item, false)?;
        Ok(())
    }

    /// 重复图片命中：真正合并本次选择的标签/文件夹/备注，并按「只补更完整信息」原则
    /// 合并来源/作者/发布日期/摘要/EXIF；已有有效值绝不被列表页或更差数据覆盖。
    #[allow(clippy::too_many_arguments)]
    fn merge_duplicate_image(
        &self,
        existing: &str,
        image: &CaptureImage,
        source: &crate::api::CaptureSource,
        resolved_source_url: Option<&str>,
        live: Option<&capture::LiveVideoBytes>,
        tags: &[String],
        folders: &[FolderId],
        note: &str,
    ) -> Result<DuplicateImageMerge> {
        let located = self.locate(existing)?;
        if located.trashed {
            return Ok(DuplicateImageMerge::Trashed);
        }
        let existing_item = read_item_json(&located.dir)?;
        if existing_item.kind != ItemKind::Image {
            return Ok(DuplicateImageMerge::Skipped);
        }
        if let Some(live) = live {
            let upgraded = self.upgrade_existing_live(
                existing,
                LiveUpgradeSource::Bytes {
                    bytes: &live.bytes,
                    ext: &live.ext,
                },
                tags,
                folders,
                note,
            )?;
            if !upgraded {
                return Ok(DuplicateImageMerge::Trashed);
            }
        }
        let mut item = read_item_json(&located.dir)?;
        let changed = merge_duplicate_image_fields(
            &mut item,
            image,
            source,
            resolved_source_url,
            tags,
            folders,
            note,
        );
        if changed {
            let was_dirty = self.mark_dirty()?;
            write_item_json(&located.dir, &item)?;
            self.db()?.update_fields(&item, false)?;
            self.finish_mutation(was_dirty)?;
        }
        Ok(DuplicateImageMerge::Applied)
    }

    /// 重复静态图命中时，把本次带上的伴生视频升级为实况：
    /// 补写不冲突的 `files/live.<ext>`、置 `is_live_photo/live_photo_video`、合并元数据并同步索引。
    /// 已存在的不同伴生文件绝不覆盖；回收站或非图片条目原样返回 `Ok(false)`。
    fn upgrade_existing_live(
        &self,
        existing: &str,
        source: LiveUpgradeSource<'_>,
        tags: &[String],
        folders: &[FolderId],
        note: &str,
    ) -> Result<bool> {
        let located = self.locate(existing)?;
        if located.trashed {
            return Ok(false);
        }
        let mut item = read_item_json(&located.dir)?;
        if item.kind != ItemKind::Image {
            return Ok(false);
        }
        let mut changed = false;
        for tag in tags {
            if !item.tags.contains(tag) {
                item.tags.push(tag.clone());
                changed = true;
            }
        }
        for folder in folders {
            if !item.folders.contains(folder) {
                item.folders.push(folder.clone());
                changed = true;
            }
        }
        if item.note.trim().is_empty() && !note.trim().is_empty() {
            item.note = note.trim().to_string();
            changed = true;
        }
        let has_companion =
            item.is_live_photo && crate::live_photo::existing_live_companion(&located.dir, &item).is_some();
        if !has_companion {
            let rel = match source {
                LiveUpgradeSource::File { path, ext } => {
                    crate::live_photo::store_live_video_file(&located.dir, path, ext)?
                }
                LiveUpgradeSource::Bytes { bytes, ext } => {
                    crate::live_photo::store_live_video_bytes(&located.dir, bytes, ext)?
                }
            };
            item.is_live_photo = true;
            item.live_photo_video = Some(rel);
            changed = true;
        }
        if changed {
            crate::sync::mark_dirty_id(self, existing)?;
            write_item_json(&located.dir, &item)?;
            self.db()?.update_fields(&item, false)?;
            crate::sync::record_updated(self, &located.dir)?;
        }
        Ok(true)
    }

    fn import_local_video_one(
        &self,
        path: &std::path::Path,
        filename: &str,
        poster: Option<&std::path::Path>,
        duration_ms: u64,
        width: u32,
        height: u32,
        explicit_source_path: Option<&str>,
    ) -> Result<ImportOutcome> {
        let bytes = fs::read(path)?;
        if bytes.is_empty() {
            return Err(CoreError::Unsupported("文件为空".to_string()));
        }
        let sha256 = hex_lower(&Sha256::digest(&bytes));
        let existing = self.db()?.find_by_sha(&sha256)?;
        if let Some(existing) = existing {
            if let Some(src) = explicit_source_path {
                self.reconcile_duplicate_source_path(&existing, src)?;
            }
            return Ok(ImportOutcome::Duplicate);
        }
        let filename = if filename.trim().is_empty() {
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("video.mp4")
                .to_string()
        } else {
            filename.to_string()
        };
        let mut ext = filename
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_default();
        if !crate::quiet_gallery::is_video_ext(&ext) {
            ext = path
                .extension()
                .and_then(|value| value.to_str())
                .map(str::to_ascii_lowercase)
                .filter(|value| crate::quiet_gallery::is_video_ext(value))
                .unwrap_or_else(|| "mp4".to_string());
        }
        let poster_bytes = poster.and_then(|poster_path| {
            let bytes = fs::read(poster_path).ok()?;
            if bytes.is_empty() {
                return None;
            }
            let poster_ext = poster_path
                .extension()
                .and_then(|value| value.to_str())
                .map(str::to_ascii_lowercase)
                .filter(|value| matches!(value.as_str(), "jpg" | "jpeg" | "png" | "webp"));
            let poster_ext = poster_ext.unwrap_or_else(|| "jpg".to_string());
            Some((bytes, poster_ext))
        });
        let palette = poster_bytes
            .as_ref()
            .and_then(|(bytes, _)| {
                let image = image::load_from_memory(bytes).ok()?;
                let orientation = meta::orientation_bytes(bytes);
                Some(palette::extract(&meta::apply_orientation(image, orientation)))
            })
            .unwrap_or_default();
        let title = title_from(&filename, "未命名");
        let added_at = now_ms();
        let id = new_id("cap");
        let staged = StagedItem::new(&self.meta_dir, &id, "video-import")?;
        let final_dir = item_dir(&self.root, added_at, &id);
        let video_rel = format!("files/original.{ext}");
        let poster_rel = poster_bytes
            .as_ref()
            .map(|(_, poster_ext)| format!("files/poster.{poster_ext}"));
        let item = ItemJson {
            schema_version: crate::model::VIDEO_ITEM_SCHEMA_VERSION,
            id: id.clone(),
            title,
            note: String::new(),
            tags: Vec::new(),
            folders: Vec::new(),
            favorite: false,
            kind: ItemKind::Video,
            status: ItemStatus::Inbox,
            added_at: ms_to_rfc3339(added_at),
            original_filename: filename,
            ext: ext.clone(),
            bytes: bytes.len() as u64,
            width,
            height,
            sha256,
            palette,
            palette_version: palette::VERSION,
            source_path: Some(
                explicit_source_path
                    .map(str::to_string)
                    .unwrap_or_else(|| path.display().to_string()),
            ),
            source_url: None,
            source_open_url: None,
            author: None,
            published_at: None,
            excerpt: None,
            reading_min: 0,
            duration_ms,
            platform: None,
            media_url: None,
            expected_bytes: None,
            video_file: Some(video_rel.clone()),
            videos: vec![ItemVideo {
                id: "v0".to_string(),
                source_key: None,
                page_url: String::new(),
                media_url: None,
                platform: String::new(),
                poster: poster_rel.clone(),
                file: Some(video_rel.clone()),
                duration_ms,
                width,
                height,
                bytes: bytes.len() as u64,
                content_sha256: None,
                content_bytes: None,
                expected_bytes: None,
                is_gif: false,
            }],
            cover: poster_rel.clone(),
            cover_derived: false,
            inline_images: Vec::new(),
            image_widths: std::collections::BTreeMap::new(),
            site_icon: None,
            author_avatar: None,
            render: None,
            read: true,
            read_progress: 0.0,
            highlights: Vec::new(),
            image_notes: Vec::new(),
            video_notes: Vec::new(),
            failed_images: Vec::new(),
            failed_images_dismissed: false,
            deleted_at: None,
            exif: None,
            quiet_doc: None,
            rating: 0,
            sources: Vec::new(),
            template: None,
            is_live_photo: false,
            live_photo_video: None,
            updated_at: None,
            rev: 0,
            chat: None,
            extra: Default::default(),
        };
        let mut moved = false;
        let result = (|| -> Result<()> {
            let staging = staged.payload();
            fs::create_dir_all(staging.join("files"))?;
            atomic_write(&staging.join("files").join(format!("original.{ext}")), &bytes)?;
            if let Some((poster_bytes, poster_ext)) = &poster_bytes {
                atomic_write(&staging.join("files").join(format!("poster.{poster_ext}")), poster_bytes)?;
            }
            write_item_json(staging, &item)?;
            if let Some(parent) = final_dir.parent() {
                fs::create_dir_all(parent)?;
            }
            if final_dir.exists() {
                return Err(CoreError::Locked(format!(
                    "条目目录已存在：{}",
                    final_dir.display()
                )));
            }
            staged.publish(&final_dir)?;
            moved = true;
            self.db()?.upsert(&item, false, None)?;
            Ok(())
        })();
        if result.is_err() {
            if moved {
                let _ = fs::remove_dir_all(&final_dir);
            }
        }
        result?;
        Ok(ImportOutcome::Imported(id))
    }

    fn import_one(&self, work: Work) -> Result<ImportOutcome> {
        let mut work = work;
        let mut explicit_source_path: Option<String> = None;
        let mut live_video: Option<(PathBuf, String)> = None;
        loop {
            match work {
                Work::WithSourcePath { inner, source_path } => {
                    explicit_source_path = Some(source_path);
                    work = *inner;
                }
                Work::WithLiveVideo { inner, video_path, video_filename } => {
                    live_video = Some((video_path, video_filename));
                    work = *inner;
                }
                other => {
                    work = other;
                    break;
                }
            }
        }
        if let Work::LocalVideo {
            path,
            filename,
            poster,
            duration_ms,
            width,
            height,
        } = work
        {
            return self.import_local_video_one(
                &path,
                &filename,
                poster.as_deref(),
                duration_ms,
                width,
                height,
                explicit_source_path.as_deref(),
            );
        }
        let mut carry_tags: Vec<String> = Vec::new();
        let (bytes, filename, source_path, source_mtime) = match work {
            Work::FileWithTags { path, tags } => {
                carry_tags = normalize_tags(&tags);
                let filename = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("未命名")
                    .to_string();
                let ext = filename
                    .rsplit_once('.')
                    .map(|(_, ext)| ext.to_ascii_lowercase())
                    .unwrap_or_default();
                if crate::quiet_gallery::is_video_ext(&ext) {
                    return self.import_local_video_one(&path, &filename, None, 0, 0, 0, explicit_source_path.as_deref());
                }
                let bytes = fs::read(&path)?;
                (
                    bytes,
                    filename,
                    Some(path.display().to_string()),
                    mtime_ms(&path),
                )
            }
            Work::File(path) => {
                let filename = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("未命名")
                    .to_string();
                let ext = filename
                    .rsplit_once('.')
                    .map(|(_, ext)| ext.to_ascii_lowercase())
                    .unwrap_or_default();
                if crate::quiet_gallery::is_video_ext(&ext) {
                    return self.import_local_video_one(&path, &filename, None, 0, 0, 0, explicit_source_path.as_deref());
                }
                let bytes = fs::read(&path)?;
                (
                    bytes,
                    filename,
                    Some(path.display().to_string()),
                    mtime_ms(&path),
                )
            }
            Work::Bytes { bytes, filename } => {
                let filename = if filename.is_empty() {
                    "粘贴的图片".to_string()
                } else {
                    filename
                };
                (bytes, filename, None, now_ms())
            }
            Work::LocalVideo { .. } => unreachable!("LocalVideo 已在函数开头处理"),
            Work::WithSourcePath { .. } | Work::WithLiveVideo { .. } => {
                unreachable!("来源包装已在函数开头展开")
            }
        };
        let source_path = explicit_source_path.clone().or(source_path);
        // 只预检元数据与 24MB 上限，不在导入线程整段读取伴生视频；超限/缺失明确记为部分失败。
        let mut live_warning: Option<String> = None;
        let live_attachment = match live_video {
            Some((video_path, video_filename)) => {
                match inspect_incoming_live_video(&video_path, &video_filename) {
                    Ok(live) => Some(live),
                    Err(reason) => {
                        live_warning = Some(format!("实况伴生视频未保存：{reason}"));
                        None
                    }
                }
            }
            None => None,
        };

        if bytes.is_empty() {
            return Err(CoreError::Unsupported("文件为空".to_string()));
        }

        let sha256 = hex_lower(&Sha256::digest(&bytes));
        // 先释放数据库锁：if let 临时守卫会活到分支末尾，分支内再取锁会自锁。
        let existing = self.db()?.find_by_sha(&sha256)?;
        if let Some(existing) = existing {
            if let Some(src) = explicit_source_path.as_deref() {
                self.reconcile_duplicate_source_path(&existing, src)?;
            }
            let mut live_upgraded = false;
            if let Some(live) = live_attachment.as_ref() {
                match self.upgrade_existing_live(
                    &existing,
                    LiveUpgradeSource::File {
                        path: &live.path,
                        ext: &live.ext,
                    },
                    &carry_tags,
                    &[],
                    "",
                ) {
                    Ok(upgraded) => live_upgraded = upgraded,
                    Err(error) => {
                        live_warning = Some(format!(
                            "实况伴生视频未保存：{}",
                            reason(&error)
                        ));
                    }
                }
                if !live_upgraded && live_warning.is_none() {
                    live_warning = Some("实况伴生视频未保存：重复条目不可升级为实况照片".to_string());
                }
            }
            if !live_upgraded && !carry_tags.is_empty() {
                // 重复导入只补缺少的标签，不覆盖已有标签，也不恢复回收站条目。
                let located = self.locate(&existing)?;
                if !located.trashed {
                    let mut item = read_item_json(&located.dir)?;
                    let mut changed = false;
                    for tag in &carry_tags {
                        if !item.tags.contains(tag) {
                            item.tags.push(tag.clone());
                            changed = true;
                        }
                    }
                    if changed {
                        crate::sync::mark_dirty_id(self, &existing)?;
                        write_item_json(&located.dir, &item)?;
                        self.db()?.update_fields(&item, false)?;
                        crate::sync::record_updated(self, &located.dir)?;
                    }
                }
            }
            return Ok(match live_warning {
                Some(warning) => ImportOutcome::DuplicatePartial(warning),
                None => ImportOutcome::Duplicate,
            });
        }

        let name_ext = filename
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_default();
        if render::is_modern_unsupported(&bytes, &name_ext) {
            return Err(CoreError::Unsupported(
                render::MODERN_UNSUPPORTED_MESSAGE.to_string(),
            ));
        }

        struct Decoded {
            ext: &'static str,
            width: u32,
            height: u32,
            palette: Vec<String>,
            render_png: Option<Vec<u8>>,
        }
        let decoded_info = if name_ext == "svg"
            || (image::guess_format(&bytes).is_err() && render::looks_like_svg(&bytes))
        {
            let raster = render::rasterize_svg(&bytes)?;
            Decoded {
                ext: "svg",
                width: raster.width,
                height: raster.height,
                palette: raster.palette,
                render_png: Some(raster.png),
            }
        } else {
            let format = image::guess_format(&bytes).map_err(|_| {
                CoreError::Unsupported("无法识别图片格式（RAW 等暂不支持）".to_string())
            })?;
            let ext = format_ext(format)
                .ok_or_else(|| CoreError::Unsupported(format!("暂不支持 {format:?} 格式")))?;
            let decoded = image::load_from_memory_with_format(&bytes, format)
                .map_err(|e| CoreError::Unsupported(format!("无法解码：{e}")))?;
            let orientation = meta::orientation_bytes(&bytes);
            let image = meta::apply_orientation(decoded, orientation);
            let width = image.width();
            let height = image.height();
            let palette = palette::extract(&image);
            let render_png = if render::needs_render(ext) {
                Some(render::render_image(&image)?.png)
            } else {
                None
            };
            Decoded {
                ext,
                width,
                height,
                palette,
                render_png,
            }
        };
        let Decoded {
            ext,
            width,
            height,
            palette,
            render_png,
        } = decoded_info;

        let title = title_from(&filename, "未命名");
        let added_at = now_ms();
        let id = new_id("cap");
        let staged = StagedItem::new(&self.meta_dir, &id, "image-import")?;
        let final_dir = item_dir(&self.root, added_at, &id);
        let mut item = ItemJson {
            schema_version: crate::model::ITEM_SCHEMA_VERSION,
            id: id.clone(),
            title,
            note: String::new(),
            tags: carry_tags,
            folders: Vec::new(),
            favorite: false,
            kind: ItemKind::Image,
            status: ItemStatus::Inbox,
            added_at: ms_to_rfc3339(added_at),
            original_filename: filename,
            ext: ext.to_string(),
            bytes: bytes.len() as u64,
            width,
            height,
            sha256,
            palette,
            palette_version: palette::VERSION,
            source_path,
            source_url: None,
            source_open_url: None,
            author: None,
            published_at: None,
            excerpt: None,
            reading_min: 0,
            duration_ms: 0,
            platform: None,
            media_url: None,
            expected_bytes: None,
            video_file: None,
            videos: Vec::new(),
            cover: None,
            cover_derived: false,
            inline_images: Vec::new(),
            image_widths: std::collections::BTreeMap::new(),
            site_icon: None,
            author_avatar: None,
            render: render_png.as_ref().map(|_| "files/render.png".to_string()),
            read: true,
            read_progress: 0.0,
            highlights: Vec::new(),
            image_notes: Vec::new(),
            video_notes: Vec::new(),
            failed_images: Vec::new(),
            failed_images_dismissed: false,
            deleted_at: None,
            exif: None,
            quiet_doc: None,
            rating: 0,
            sources: Vec::new(),
            template: None,
            is_live_photo: false,
            live_photo_video: None,
            updated_at: None,
            rev: 0,
            chat: None,
            extra: Default::default(),
        };

        let mut moved = false;
        let result = (|| -> Result<()> {
            let staging = staged.payload();
            fs::create_dir_all(staging.join("files"))?;
            let original = staging.join("files").join(format!("original.{ext}"));
            atomic_write(&original, &bytes)?;
            set_mtime(&original, source_mtime);
            if let Some(png) = &render_png {
                atomic_write(&staging.join("files").join("render.png"), png)?;
            }
            if let Some(live) = &live_attachment {
                // 流式复制伴生视频并限制在 24MB 内；复制失败保留静态主图但必须上报部分失败。
                match crate::live_photo::store_live_video_file(staging, &live.path, &live.ext) {
                    Ok(rel) => {
                        item.is_live_photo = true;
                        item.live_photo_video = Some(rel);
                    }
                    Err(error) => {
                        live_warning = Some(format!(
                            "实况伴生视频未保存：{}",
                            reason(&error)
                        ));
                    }
                }
            }
            write_item_json(staging, &item)?;
            crate::sync::mark_dirty_id(self, &id)?;
            if let Some(parent) = final_dir.parent() {
                fs::create_dir_all(parent)?;
            }
            if final_dir.exists() {
                return Err(CoreError::Locked(format!(
                    "条目目录已存在：{}",
                    final_dir.display()
                )));
            }
            staged.publish(&final_dir)?;
            moved = true;
            self.db()?.upsert(&item, false, None)?;
            Ok(())
        })();

        if result.is_err() {
            if moved {
                let _ = fs::remove_dir_all(&final_dir);
            }
        }
        result?;
        crate::sync::record_created(self, &final_dir)?;
        Ok(match live_warning {
            Some(warning) => ImportOutcome::ImportedPartial(id, warning),
            None => ImportOutcome::Imported(id),
        })
    }

    fn capture_images(
        &self,
        payload: &CapturePayload,
        resolved: &HashMap<String, DownloadResult>,
        resolved_live: &HashMap<String, capture::LiveVideoResolution>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport> {
        let total = payload.images.len();
        let mut report = CaptureReport::default();
        let tags = normalize_tags(&payload.tags);
        let folders =
            self.valid_capture_folders_with_warnings(&payload.folders, &mut report.warnings)?;
        let note = payload.note.trim().to_string();

        for (index, image) in payload.images.iter().enumerate() {
            let current = [
                image.alt.trim(),
                image.caption.trim(),
                payload.source.title.trim(),
            ]
            .into_iter()
            .find(|value| !value.is_empty())
            .unwrap_or(&image.url)
            .to_string();

            let key = capture_image_key(index, image);
            let outcome = resolved
                .get(&key)
                .cloned()
                .unwrap_or_else(|| Err("missing_image".to_string()));
            match outcome {
                Ok(downloaded) => {
                    let live_resolution = resolved_live.get(&key);
                    let live_ready = live_resolution.and_then(|resolution| match resolution {
                        capture::LiveVideoResolution::Ready(live) => Some(live),
                        _ => None,
                    });
                    let existing = self.db()?.find_by_sha(&downloaded.sha256)?;
                    let mut main_saved = false;
                    let (source_url, source_warning) =
                        resolve_image_source_url(image, &payload.source);
                    if let Some(existing) = existing {
                        match self.merge_duplicate_image(
                            &existing,
                            image,
                            &payload.source,
                            source_url.as_deref(),
                            live_ready,
                            &tags,
                            &folders,
                            &note,
                        ) {
                            Ok(merge) => {
                                report.duplicates += 1;
                                match merge {
                                    DuplicateImageMerge::Applied => {
                                        main_saved = true;
                                        if let Some(warning) = source_warning {
                                            push_capture_warning(&mut report.warnings, warning);
                                        }
                                    }
                                    DuplicateImageMerge::Trashed => {
                                        report.duplicate_skipped += 1;
                                        push_capture_warning(
                                            &mut report.warnings,
                                            "相同图片已在回收站，未应用标签/文件夹/备注改动，请先恢复后再重试",
                                        );
                                    }
                                    DuplicateImageMerge::Skipped => {
                                        report.duplicate_skipped += 1;
                                        push_capture_warning(
                                            &mut report.warnings,
                                            "相同图片对应的已有条目不可合并，未应用标签/文件夹/备注改动",
                                        );
                                    }
                                }
                            }
                            Err(error) => report.failed.push((image.url.clone(), reason(&error))),
                        }
                    } else {
                        match self.store_captured_image(
                            image,
                            &payload.source,
                            source_url,
                            &downloaded,
                            live_ready,
                            &tags,
                            &folders,
                            &note,
                        ) {
                            Ok(id) => {
                                report.accepted += 1;
                                report.items.push(id);
                                main_saved = true;
                                if let Some(warning) = source_warning {
                                    push_capture_warning(&mut report.warnings, warning);
                                }
                            }
                            Err(error) => {
                                report.failed.push((image.url.clone(), reason(&error)));
                            }
                        }
                    }
                    if main_saved {
                        if let Some(capture::LiveVideoResolution::Failed(reason)) = live_resolution
                        {
                            report
                                .failed
                                .push((image.url.clone(), format!("实况伴生视频未保存：{reason}")));
                        }
                    }
                }
                Err(reason) => report.failed.push((image.url.clone(), reason)),
            }

            progress(ImportProgress {
                done: index + 1,
                total,
                current,
                duplicates: report.duplicates,
                failed: report.failed.len(),
            });
        }
        Ok(report)
    }

    #[allow(clippy::too_many_arguments)]
    fn store_captured_image(
        &self,
        image: &CaptureImage,
        source: &crate::api::CaptureSource,
        source_url: Option<String>,
        downloaded: &capture::DownloadedImage,
        live_video: Option<&capture::LiveVideoBytes>,
        tags: &[String],
        folders: &[FolderId],
        note: &str,
    ) -> Result<ItemId> {
        let filename =
            choose_image_filename(&image.url, &downloaded.ext, &downloaded.sha256);
        let title = choose_image_title(image, source, &filename);
        let published_at = clean_option(image.published_at.as_deref())
            .or_else(|| clean_option(source.published_at.as_deref()));
        let added_at = now_ms();
        let id = new_id("cap");
        let staged = StagedItem::new(&self.meta_dir, &id, "image-capture")?;
        let final_dir = item_dir(&self.root, added_at, &id);
        let source_open_url = crate::article::resolve_source_open_url(
            source.private_url.as_deref(),
            source_url.as_deref().unwrap_or(""),
        );
        let item = ItemJson {
            schema_version: crate::model::ITEM_SCHEMA_VERSION,
            id: id.clone(),
            title,
            note: note.to_string(),
            tags: tags.to_vec(),
            status: initial_status(folders),
            folders: folders.to_vec(),
            favorite: false,
            kind: ItemKind::Image,
            added_at: ms_to_rfc3339(added_at),
            original_filename: filename,
            ext: downloaded.ext.to_string(),
            bytes: downloaded.bytes.len() as u64,
            width: downloaded.width,
            height: downloaded.height,
            sha256: downloaded.sha256.clone(),
            palette: downloaded.palette.clone(),
            palette_version: palette::VERSION,
            source_path: None,
            source_url,
            source_open_url,
            author: effective_image_author(image, source),
            published_at,
            excerpt: clean_option(source.excerpt.as_deref()),
            reading_min: 0,
            duration_ms: 0,
            platform: None,
            media_url: None,
            expected_bytes: None,
            video_file: None,
            videos: Vec::new(),
            cover: None,
            cover_derived: false,
            inline_images: Vec::new(),
            image_widths: std::collections::BTreeMap::new(),
            site_icon: None,
            author_avatar: None,
            render: downloaded.render.as_ref().map(|_| "files/render.png".to_string()),
            read: false,
            read_progress: 0.0,
            highlights: Vec::new(),
            image_notes: Vec::new(),
            video_notes: Vec::new(),
            failed_images: Vec::new(),
            failed_images_dismissed: false,
            deleted_at: None,
            exif: image
                .exif
                .as_ref()
                .map(crate::model::ItemExif::from_api)
                .filter(|exif| !exif.is_empty()),
            quiet_doc: None,
            rating: 0,
            sources: Vec::new(),
            template: None,
            is_live_photo: live_video.is_some(),
            live_photo_video: live_video
                .map(|live| crate::live_photo::live_video_rel(&live.ext)),
            updated_at: None,
            rev: 0,
            chat: None,
            extra: Default::default(),
        };

        let mut moved = false;
        let result = (|| -> Result<()> {
            let staging = staged.payload();
            fs::create_dir_all(staging.join("files"))?;
            let original = staging
                .join("files")
                .join(format!("original.{}", downloaded.ext));
            atomic_write(&original, &downloaded.bytes)?;
            if let Some(render) = &downloaded.render {
                atomic_write(&staging.join("files").join("render.png"), &render.png)?;
            }
            if let Some(live) = live_video {
                atomic_write(
                    &staging.join("files").join(format!("live.{}", live.ext)),
                    &live.bytes,
                )?;
            }
            let mut item = item;
            crate::model::scrub_public_item_fields(&mut item);
            write_item_json(staging, &item)?;
            crate::sync::mark_dirty_id(self, &id)?;
            if let Some(parent) = final_dir.parent() {
                fs::create_dir_all(parent)?;
            }
            if final_dir.exists() {
                return Err(CoreError::Locked(format!(
                    "条目目录已存在：{}",
                    final_dir.display()
                )));
            }
            staged.publish(&final_dir)?;
            moved = true;
            self.db()?.upsert(&item, false, None)?;
            Ok(())
        })();

        if result.is_err() {
            if moved {
                let _ = fs::remove_dir_all(&final_dir);
            }
        }
        result?;
        crate::sync::record_created(self, &final_dir)?;
        Ok(id)
    }

    /// 命中重复时把本次剪藏的标签/文件夹/备注并进已有文章（不白抓一遍全扔掉）。
    /// 返回未应用项/无效文件夹等明确警告，供扩展结果卡与通知如实展示。
    fn apply_duplicate_article_meta_locked(
        &self,
        id: &ItemId,
        payload: &CapturePayload,
    ) -> Result<Vec<String>> {
        let mut warnings = Vec::new();
        let tags = normalize_tags(&payload.tags);
        let folders =
            self.valid_capture_folders_with_warnings(&payload.folders, &mut warnings)?;
        let note = payload.note.trim();
        let located = self.locate(id)?;
        if located.trashed {
            push_capture_warning(
                &mut warnings,
                "相同文章已在回收站，未应用标签/文件夹/备注改动，请先恢复后再重试",
            );
            return Ok(warnings);
        }
        if tags.is_empty()
            && folders.is_empty()
            && note.is_empty()
            && payload.video.is_none()
            && payload.videos.is_empty()
        {
            return Ok(warnings);
        }
        let mut item = read_item_json(&located.dir)?;
        let mut changed = false;
        changed |= payload.video.is_some() || !payload.videos.is_empty();
        for tag in tags {
            if !item.tags.contains(&tag) {
                item.tags.push(tag);
                changed = true;
            }
        }
        for folder in folders {
            if !item.folders.contains(&folder) {
                item.folders.push(folder);
                changed = true;
            }
        }
        if merge_note_text(&mut item.note, note) {
            changed = true;
        }
        if item.status == ItemStatus::Inbox && !item.folders.is_empty() {
            item.status = ItemStatus::Filed;
            changed = true;
        }
        if !changed {
            return Ok(warnings);
        }
        attach_video_metadata(&located.dir, &mut item, &payload.effective_videos())?;
        crate::model::scrub_public_item_fields(&mut item);
        let was_dirty = self.mark_dirty()?;
        crate::sync::mark_dirty_id(self, id)?;
        write_item_json(&located.dir, &item)?;
        self.db()?.update_fields(&item, false)?;
        self.finish_mutation(was_dirty)?;
        crate::sync::record_updated(self, &located.dir)?;
        Ok(warnings)
    }

    /// 「强制重抓」：正文相同（重复）时只补上次没抓到的图片/快照与分类标签，
    /// 原地更新已有条目，保住条目 ID、划词高亮与 Quiet 关联。
    fn refresh_duplicate_article(
        &self,
        existing: &ItemId,
        payload: &CapturePayload,
        resolved: &HashMap<String, DownloadResult>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport> {
        let article = payload
            .article
            .as_ref()
            .ok_or_else(|| CoreError::Unsupported("文章捕获缺少 article".to_string()))?;
        if article.chat.is_some() {
            return Err(CoreError::Unsupported(
                "AI 对话条目按范围续存或独立保存，不支持普通文章重抓覆盖".to_string(),
            ));
        }
        let located = self.locate(existing)?;
        if located.trashed {
            return Err(CoreError::Unsupported(
                "文章在回收站，先恢复再强制重抓".to_string(),
            ));
        }
        let mut item = read_item_json(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Err(CoreError::Unsupported(format!("条目 {existing} 不是文章")));
        }
        if item.chat.is_some() {
            return Err(CoreError::Unsupported(
                "普通文章重抓不能覆盖 AI 对话条目".to_string(),
            ));
        }
        let source_url = payload.source.url.trim();
        let cleaned_markdown = crate::article::scrub_share_token_urls_in_text(&article.markdown);
        let mut report = CaptureReport::default();
        if let Some(warning) = article_source_warning(source_url) {
            push_capture_warning(&mut report.warnings, warning);
        }
        // 在同卷独立目录组装整套新资源（先复制旧文件，再覆盖本次抓到的资源），
        // 全部校验通过后才以目录切换提交，失败/崩溃不会留下「新正文 + 旧快照」拼接体。
        let stamp = crate::util::new_ulid();
        let stage_root = located.dir.join(format!(".recapture-stage-{stamp}"));
        let files = stage_root.join("files");
        let _stage_guard = StageDirGuard {
            path: stage_root.clone(),
        };
        crate::recapture::copy_tree(&located.dir.join("files"), &files)?;
        let mut mapping: HashMap<String, String> = HashMap::new();
        let mut cover: Option<(String, u32, u32, Vec<String>)> = None;
        let mut inline_images: Vec<crate::model::ItemInlineImage> = Vec::new();
        let mut inline_data_count = 0usize;
        let mut dropped_images: HashSet<String> = HashSet::new();
        let video_payloads = payload.effective_videos();
        let poster_urls = video_poster_urls(&video_payloads);
        let mut poster_bytes: HashMap<String, capture::DownloadedImage> = HashMap::new();
        // 同一内容只落盘一次：封面、快照重复图按 SHA 复用首个文件。
        let mut saved_images_by_sha: HashMap<String, (String, u32, u32)> = HashMap::new();
        // 视频封面只在与本次已落盘图片同一 URL 且同一内容时复用，避免另存一份重复字节。
        let mut saved_image_urls: HashMap<String, (String, u32, u32, String)> = HashMap::new();
        let mut cover_exif: Option<crate::model::ItemExif> = None;
        let mut fallback_exif: Option<crate::model::ItemExif> = None;
        for (idx, image) in payload.images.iter().enumerate() {
            let key = capture_image_key(idx, image);
            let outcome = resolved
                .get(&key)
                .cloned()
                .unwrap_or_else(|| Err("missing_image".to_string()));
            match outcome {
                Ok(downloaded) => {
                    if downloaded.fully_transparent {
                        if article.require_all_images {
                            report.failed.push((image.url.clone(), "配图没有有效内容".to_owned()));
                        }
                        add_capture_dropped_url(&mut dropped_images, source_url, &image.url);
                        for fallback in &image.fallback_urls {
                            let fallback = fallback.trim();
                            if !fallback.is_empty() && fallback != image.url.trim() {
                                add_capture_dropped_url(&mut dropped_images, source_url, fallback);
                            }
                        }
                        continue;
                    }
                    if image.url.trim().starts_with("data:") {
                        let too_big = downloaded.bytes.len() > capture::MAX_INLINE_DATA_IMAGE_BYTES;
                        let too_many = inline_data_count >= capture::MAX_INLINE_DATA_IMAGES;
                        if too_big || too_many {
                            let reason = if too_big {
                                "内联图片超过 2MB 上限，已跳过".to_string()
                            } else {
                                format!(
                                    "内联图片超过单页 {} 张上限，已跳过",
                                    capture::MAX_INLINE_DATA_IMAGES
                                )
                            };
                            report
                                .failed
                                .push(("data:image;(inline)".to_string(), reason));
                            continue;
                        }
                        inline_data_count += 1;
                    }
                    if let Some(exif) = image.exif.as_ref() {
                        let converted = crate::model::ItemExif::from_api(exif);
                        if !converted.is_empty() {
                            if image.role.eq_ignore_ascii_case("cover") && cover_exif.is_none() {
                                cover_exif = Some(converted.clone());
                            }
                            fallback_exif.get_or_insert(converted);
                        }
                    }
                    // 视频专属封面借道浏览器取字节：正文没以图片语法引用时不留冗余文件。
                    if let Some((raw_key, normalized_key)) =
                        matched_poster_keys(&poster_urls, &image.url)
                    {
                        poster_bytes.insert(raw_key, downloaded.clone());
                        if !normalized_key.is_empty() {
                            poster_bytes.insert(normalized_key, downloaded.clone());
                        }
                        if !image.role.eq_ignore_ascii_case("cover")
                            && !markdown_references_image(&cleaned_markdown, &image.url)
                        {
                            continue;
                        }
                    }
                    let is_cover = image.role.eq_ignore_ascii_case("cover") && cover.is_none();
                    // 快照或不同 URL 变体抓到同一字节时不重复保存，直接映射到首个文件。
                    if let Some((existing_rel, width, height)) =
                        saved_images_by_sha.get(&downloaded.sha256).cloned()
                    {
                        add_capture_mapping(&mut mapping, source_url, &image.url, &existing_rel);
                        for fallback in &image.fallback_urls {
                            let fallback = fallback.trim();
                            if !fallback.is_empty() && fallback != image.url.trim() {
                                add_capture_mapping(
                                    &mut mapping,
                                    source_url,
                                    fallback,
                                    &existing_rel,
                                );
                            }
                        }
                        if is_cover && cover.is_none() {
                            cover = Some((existing_rel.clone(), width, height, downloaded.palette.clone()));
                        }
                        record_saved_image_url(
                            &mut saved_image_urls,
                            source_url,
                            &image.url,
                            &existing_rel,
                            width,
                            height,
                            &downloaded.sha256,
                        );
                        for fallback in &image.fallback_urls {
                            let fallback = fallback.trim();
                            if !fallback.is_empty() && fallback != image.url.trim() {
                                record_saved_image_url(
                                    &mut saved_image_urls,
                                    source_url,
                                    fallback,
                                    &existing_rel,
                                    width,
                                    height,
                                    &downloaded.sha256,
                                );
                            }
                        }
                        continue;
                    }
                    let (relative, original_rel) = captured_image_paths(is_cover, &downloaded);
                    if let Some(original_rel) = original_rel.as_deref() {
                        let original_path = stage_root.join(original_rel);
                        write_staged_media(&original_path, original_rel, &downloaded.bytes)?;
                    }
                    if original_rel.is_none() {
                        rename_legacy_png_cover(
                            &stage_root,
                            item.cover.as_deref(),
                            &relative,
                            &downloaded,
                        );
                    }
                    let path = stage_root.join(&relative);
                    let payload_bytes = downloaded
                        .render
                        .as_ref()
                        .map(|render| render.png.as_slice())
                        .unwrap_or(downloaded.bytes.as_slice());
                    write_staged_media(&path, &relative, payload_bytes)?;
                    let (display_w, display_h) = downloaded
                        .render
                        .as_ref()
                        .map(|render| (render.width, render.height))
                        .unwrap_or((downloaded.width, downloaded.height));
                    saved_images_by_sha
                        .entry(downloaded.sha256.clone())
                        .or_insert_with(|| (relative.clone(), display_w, display_h));
                    record_saved_image_url(
                        &mut saved_image_urls,
                        source_url,
                        &image.url,
                        &relative,
                        display_w,
                        display_h,
                        &downloaded.sha256,
                    );
                    add_capture_mapping(&mut mapping, source_url, &image.url, &relative);
                    for fallback in &image.fallback_urls {
                        let fallback = fallback.trim();
                        if !fallback.is_empty() && fallback != image.url.trim() {
                            add_capture_mapping(&mut mapping, source_url, fallback, &relative);
                            record_saved_image_url(
                                &mut saved_image_urls,
                                source_url,
                                fallback,
                                &relative,
                                display_w,
                                display_h,
                                &downloaded.sha256,
                            );
                        }
                    }
                    // 正文引用到的图（含被正文引用的封面）写入尺寸表；仅作列表封面的图
                    // 已由 item.cover 记录，不重复混进 inline_images。
                    let keep_inline = !is_cover
                        || cover_referenced_in_markdown(&cleaned_markdown, image);
                    if keep_inline && !inline_images.iter().any(|saved| saved.path == relative) {
                        inline_images.push(crate::model::ItemInlineImage {
                            path: relative.clone(),
                            width: display_w,
                            height: display_h,
                        });
                    }
                    if is_cover && cover.is_none() {
                        cover = Some((relative, display_w, display_h, downloaded.palette.clone()));
                    }
                }
                Err(reason) => report.failed.push((image.url.clone(), reason)),
            }
        }
        capture::drop_snapshot_only_failures(&payload.images, &mut report.failed);
        ensure_article_images_complete(article, &report)?;

        let template = article.template.clone().map(|mut template| {
            template.rewrite_images(&mapping, &dropped_images);
            template
        });
        let rewritten = article::rewrite_markdown_urls(&cleaned_markdown, &mapping);
        let rewritten = article::strip_markdown_image_urls(&rewritten, &dropped_images);
        let rewritten = capture::localize_quote_avatars(&stage_root, &rewritten, &article.quote_avatars);
        // 按稳定来源身份把本次视频对回旧条目 ID：命中的沿用旧 ID 与资源，
        // 认不出的新视频分配不冲突的新 ID，未匹配的旧视频保留为旧版资源。
        let (video_payloads, rewritten) =
            remap_video_payload_ids(&item, &video_payloads, &rewritten);
        let mut prepared = prepare_videos(
            &stage_root,
            &video_payloads,
            source_url,
            &poster_bytes,
            resolved,
            &rewritten,
            &saved_image_urls,
        )?;
        // 先把已有本地下载状态与封面并回来，再用合并后的本地 poster 重写正文。
        carry_over_existing_videos(&located.dir, &item, &mut prepared.videos);
        for video in &prepared.videos {
            if let Some(poster) = video.poster.as_deref() {
                prepared.markdown =
                    article::rewrite_video_poster(&prepared.markdown, &video.id, poster);
            }
        }
        let rewritten = crate::article::scrub_share_token_urls_in_text(&prepared.markdown);
        // 覆盖前自动留存一份旧版备份（单条最多保留最近 3 份），避免误覆盖丢正文或元数据。
        crate::recapture::backup_article_before_overwrite(&located.dir)?;
        if !item.highlights.is_empty() {
            let (reanchored, _) = crate::recapture::reanchor_highlights(&item.highlights, &rewritten);
            item.highlights = reanchored;
        }
        atomic_write(&files.join("content.md"), rewritten.as_bytes())?;
        if !article.html.trim().is_empty() {
            let raw = article.html.clone();
            let snapshot = if crate::snapshot::is_full_document(&raw) {
                crate::snapshot::sanitize(&raw, source_url, &mapping)
            } else {
                article::sanitize_html(&raw, source_url, &mapping)
            };
            atomic_write(&files.join("snapshot.html"), snapshot.as_bytes())?;
        }
        if let Some(bytes) = payload
            .site_icon
            .as_deref()
            .and_then(capture::decode_site_icon)
        {
            let path = files.join("site-icon.png");
            if atomic_write(&path, &bytes).is_ok() {
                item.site_icon = Some("files/site-icon.png".to_string());
            }
        }
        if let Some(bytes) = payload
            .author_avatar
            .as_deref()
            .and_then(capture::decode_author_avatar)
        {
            let path = files.join("avatar.png");
            if atomic_write(&path, &bytes).is_ok() {
                item.author_avatar = Some("files/avatar.png".to_string());
            }
        }

        for tag in normalize_tags(&payload.tags) {
            if !item.tags.contains(&tag) {
                item.tags.push(tag);
            }
        }
        let folders =
            self.valid_capture_folders_with_warnings(&payload.folders, &mut report.warnings)?;
        for folder in folders {
            if !item.folders.contains(&folder) {
                item.folders.push(folder);
            }
        }
        let note = payload.note.trim();
        merge_note_text(&mut item.note, note);
        if item.status == ItemStatus::Inbox && !item.folders.is_empty() {
            item.status = ItemStatus::Filed;
        }
        item.bytes = rewritten.len() as u64;
        item.inline_images = inline_images;
        item.template = template;
        if let Some((relative, width, height, palette)) = cover {
            item.cover = Some(relative);
            item.cover_derived = false;
            item.width = width;
            item.height = height;
            item.palette = palette;
            item.palette_version = palette::VERSION;
        } else if (item.cover.is_none() || item.cover_derived)
            && let Some(poster) = &prepared.first_poster
        {
            // 文章没有自有配图封面，或旧封面本来就是视频封面派生：用当前视频封面重建，
            // 内容寻址的新文件与引用、尺寸、配色一起提交，绝不沿用旧字节。
            let (relative, width, height, palette) = poster_as_cover(&stage_root, poster)?;
            let previous_derived = item.cover.take();
            item.cover = Some(relative);
            item.cover_derived = true;
            item.width = width;
            item.height = height;
            item.palette = palette;
            item.palette_version = palette::VERSION;
            if let Some(previous) = previous_derived
                && previous.starts_with("files/cover-")
                && item.cover.as_deref() != Some(previous.as_str())
            {
                let _ = fs::remove_file(stage_root.join(previous));
            }
        }
        item.failed_images = capture::unique_failed_image_urls(&report.failed);
        item.failed_images_dismissed = false;
        // 摘要同样属于正文派生：载荷没给新摘要时按已提交的新正文重建，避免旧正文词留在搜索摘要。
        let excerpt = clean_option(payload.source.excerpt.as_deref()).or_else(|| {
            let text = if article.text.trim().is_empty() {
                article::plain_text(&rewritten)
            } else {
                article.text.clone()
            };
            let excerpt = article::truncate_utf8(&text, 200).replace('\n', " ");
            clean_option(Some(&excerpt))
        });
        item.excerpt = excerpt.map(|s| crate::article::scrub_share_token_urls_in_text(&s));
        item.sha256 = hex_lower(&Sha256::digest(crate::article::scrub_share_token_urls_in_text(&article.markdown).as_bytes()));
        item.reading_min = if article.reading_min > 0 {
            article.reading_min
        } else {
            estimate_reading_min(&article::plain_text(&rewritten))
        };
        if !payload.source.title.trim().is_empty() {
            item.title = payload.source.title.trim().to_string();
        }
        if let Some(author) = clean_option(payload.source.author.as_deref()) {
            item.author = Some(author);
        }
        if let Some(published) = clean_option(payload.source.published_at.as_deref()) {
            item.published_at = Some(published);
        }
        if let Some(exif) = cover_exif.or(fallback_exif) {
            item.exif = Some(exif);
        }
        let videos = prepared.videos;
        if !videos.is_empty() {
            let first = &videos[0];
            if item
                .platform
                .as_deref()
                .map(str::trim)
                .filter(|platform| !platform.is_empty())
                .is_none()
            {
                item.platform = Some(first.platform.clone()).filter(|p| !p.trim().is_empty());
            }
            if item.media_url.is_none() {
                item.media_url = first.media_url.clone();
            }
            if item.duration_ms == 0 && first.duration_ms > 0 {
                item.duration_ms = first.duration_ms;
            }
            if item.expected_bytes.is_none() {
                item.expected_bytes = first.expected_bytes;
            }
            item.videos = videos;
        }
        // 写入暂存 item.json 并校验整套资源，再一次性切换提交；同步保留完整上一版。
        crate::model::scrub_public_item_fields(&mut item);
        write_item_json(&stage_root, &item)?;
        verify_staged_article(&stage_root, &item, &rewritten)?;
        crate::sync::mark_dirty_id(self, existing)?;
        crate::recapture::commit_staged_article(
            &self.root,
            &located.dir,
            &stage_root,
            &stamp,
            &item,
        )?;
        {
            let db = self.db()?;
            // 正文文件已整体替换：先从同一份已提交正文刷新正文列与 FTS，再写可编辑字段，
            // 使合并搜索列与正文组都命中新内容、不再保留旧正文。
            db.update_article_body(&item.id, &rewritten)?;
            db.update_fields(&item, false)?;
            let slots = crate::clip_images::article_image_slots(&item, Some(&rewritten));
            db.replace_clip_article_rows(&item.id, &slots)?;
        }
        crate::sync::record_content_changed(self, &located.dir)?;
        progress(ImportProgress {
            done: 1,
            total: 1,
            current: item.title.clone(),
            duplicates: 1,
            failed: report.failed.len(),
        });
        Ok(CaptureReport {
            duplicates: 1,
            items: vec![existing.clone()],
            ..report
        })
    }

    /// 预演旧剪藏重新抓取的差异与批注保留情况（不写盘、不下载图片），供询问弹窗展示。
    pub fn preview_article_recapture(
        &self,
        existing: &ItemId,
        payload: &CapturePayload,
    ) -> Result<crate::recapture::RecapturePreview> {
        let article = payload
            .article
            .as_ref()
            .ok_or_else(|| CoreError::Unsupported("文章重抓预演缺少 article".to_string()))?;
        let located = self.locate(existing)?;
        if located.trashed {
            return Err(CoreError::Unsupported(
                "文章在回收站，先恢复再重新抓取".to_string(),
            ));
        }
        let item = read_item_json(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Err(CoreError::Unsupported(format!("条目 {existing} 不是文章")));
        }
        if item.chat.is_some() || article.chat.is_some() {
            return Err(CoreError::Unsupported(
                "普通文章与 AI 对话条目不能互相重抓".to_string(),
            ));
        }
        let old_markdown = fs::read_to_string(located.dir.join("files").join("content.md"))
            .unwrap_or_default();
        let old_image_count = crate::recapture::count_markdown_images(&old_markdown);
        let old_snapshot = crate::recapture::RecaptureSnapshot {
            title: item.title.clone(),
            author: item.author.clone(),
            published_at: item.published_at.clone(),
            has_author_avatar: item.author_avatar.is_some(),
            markdown: old_markdown,
            image_count: old_image_count,
            video_count: item.videos.len(),
        };
        let new_title = {
            let from_source = payload.source.title.trim();
            if from_source.is_empty() {
                article::first_heading(&crate::article::scrub_share_token_urls_in_text(&article.markdown))
                    .unwrap_or_else(|| item.title.clone())
            } else {
                from_source.to_string()
            }
        };
        let new_videos = payload.effective_videos();
        let preview_markdown = crate::article::scrub_share_token_urls_in_text(&article.markdown);
        let new_image_count = crate::recapture::count_markdown_images(&preview_markdown);
        let new_snapshot = crate::recapture::RecaptureSnapshot {
            title: new_title,
            author: clean_option(payload.source.author.as_deref()),
            published_at: clean_option(payload.source.published_at.as_deref()),
            has_author_avatar: payload
                .author_avatar
                .as_deref()
                .and_then(capture::decode_author_avatar)
                .is_some(),
            markdown: preview_markdown,
            image_count: new_image_count,
            video_count: new_videos.len(),
        };
        Ok(crate::recapture::analyze_recapture(
            &old_snapshot,
            &new_snapshot,
            &item.highlights,
        ))
    }

    /// 按用户在询问弹窗中的选择应用重抓结果：覆盖当前剪藏（先备份 + 重锚批注）或另存为一条新剪藏。
    pub fn apply_article_recapture(
        &self,
        existing: &ItemId,
        payload: &CapturePayload,
        choice: crate::recapture::RecaptureChoice,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport> {
        self.ensure_writable()?;
        if payload.kind != CaptureKind::Article {
            return Err(CoreError::Unsupported("重抓仅支持文章剪藏".to_string()));
        }
        if payload.images.len() > capture::MAX_ARTICLE_IMAGES {
            return Err(CoreError::Unsupported(format!(
                "图片数量超过上限 {}",
                capture::MAX_ARTICLE_IMAGES
            )));
        }
        let article = payload
            .article
            .as_ref()
            .ok_or_else(|| CoreError::Unsupported("文章重抓缺少 article".to_string()))?;
        if article.markdown.len() > capture::MAX_MARKDOWN_BYTES {
            return Err(CoreError::Unsupported("文章 Markdown 超过 1MB".to_string()));
        }
        if article.html.len() > capture::MAX_HTML_BYTES {
            return Err(CoreError::Unsupported("文章 HTML 超过 16MB".to_string()));
        }
        if let Some(template) = article.template.as_ref() {
            template.validate_limits().map_err(|error| match error {
                crate::TemplateLimitError::TooLarge(code) => {
                    CoreError::Unsupported(format!("模板超过限额：{code}"))
                }
                crate::TemplateLimitError::Invalid(code) => {
                    CoreError::Unsupported(format!("模板结构无效：{code}"))
                }
            })?;
        }
        if article.chat.is_some() {
            return Err(CoreError::Unsupported(
                "AI 对话载荷按范围续存或独立保存，不支持普通文章重抓".to_string(),
            ));
        }
        let existing_item = read_item_json(&self.locate(existing)?.dir)?;
        if existing_item.chat.is_some() {
            return Err(CoreError::Unsupported(
                "普通文章重抓不能覆盖 AI 对话条目".to_string(),
            ));
        }
        let referer = clean_option(Some(payload.source.url.as_str()));
        let mut resolved: HashMap<String, DownloadResult> = HashMap::new();
        for (idx, image) in payload.images.iter().enumerate() {
            let key = capture_image_key(idx, image);
            if resolved.contains_key(&key) {
                continue;
            }
            let outcome = capture::resolve_image(image, referer.as_deref());
            resolved.insert(key, outcome);
        }
        resolve_video_poster_fallbacks(payload, &mut resolved);
        let guard = self.write_guard()?;
        let was_dirty = self.mark_dirty()?;
        let mut events = Vec::new();
        let mut record = |event| events.push(event);
        let result = match choice {
            crate::recapture::RecaptureChoice::Overwrite => {
                self.refresh_duplicate_article(existing, payload, &resolved, &mut record)
            }
            crate::recapture::RecaptureChoice::CreateNew => {
                self.capture_article_inner(payload, &resolved, &mut record, true)
            }
        };
        // 失败时保留索引脏标记，下次维护打开会重建，绝不把半写入当干净。
        let outcome = match result {
            Ok(report) => self.finish_mutation(was_dirty).map(|()| report),
            Err(error) => Err(error),
        };
        drop(guard);
        for event in events {
            progress(event);
        }
        outcome
    }

    /// 同对话 URL 原地续存：旧轮次逐字保留（划词高亮/批注锚点不动），只追加新轮次与新图片。
    fn merge_chat_article(
        &self,
        existing: &ItemId,
        payload: &CapturePayload,
        resolved: &HashMap<String, DownloadResult>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport> {
        let article = payload
            .article
            .as_ref()
            .ok_or_else(|| CoreError::Unsupported("文章捕获缺少 article".to_string()))?;
        let incoming_raw = article
            .chat
            .as_ref()
            .ok_or_else(|| CoreError::Unsupported("缺少对话归档".to_string()))?;
        let mut incoming_clean = incoming_raw.clone();
        crate::chat::scrub_chat_archive(&mut incoming_clean);
        let incoming = &incoming_clean;
        let located = self.locate(existing)?;
        if located.trashed {
            return Err(CoreError::Unsupported(
                "对话在回收站，请先恢复再续存".to_string(),
            ));
        }
        let files_dir = located.dir.join("files");
        fs::create_dir_all(&files_dir)?;
        let mut item = read_item_json(&located.dir)?;
        let old_markdown = fs::read_to_string(files_dir.join("content.md")).unwrap_or_default();
        let mut base = item.chat.clone().unwrap_or_else(|| incoming.clone());
        crate::chat::scrub_chat_archive(&mut base);
        let normalized_source = crate::article::scrub_share_token_url(
            &crate::chat::normalize_source_url(
                if incoming.source_url.trim().is_empty() {
                    payload.source.url.trim()
                } else {
                    incoming.source_url.trim()
                },
            ),
        );
        // 本地已落盘图片（`files/inline/…`）与本次远端/内联重试图片的可靠对应：
        // 只采信旧归档里同 URL 已记录本地路径的图片块，以及本次已解析且内容寻址路径唯一的图片；
        // 无法证明对应（未下载成功、或旧路径与新内容哈希不一致）时不建立映射，按冲突保留两轮。
        let question_image_aliases =
            question_image_aliases(&base, resolved, &payload.images);
        let (mut merged, appended) =
            crate::chat::merge_rounds_with_question_images(&base, incoming, &question_image_aliases);
        merged.source_url = normalized_source.clone();
        let incoming_title = payload.source.title.trim();
        let title = if incoming_title.is_empty() {
            item.title.clone()
        } else {
            incoming_title.to_string()
        };
        if !title.is_empty() {
            merged.title = title.clone();
        }
        crate::chat::scrub_chat_archive(&mut merged);

        // 新轮次配图：只落盘尚未本地化的图片，旧轮次已有本地路径原样保留。
        let mut resolved_by_url: HashMap<&str, &DownloadResult> = HashMap::new();
        for (idx, image) in payload.images.iter().enumerate() {
            if let Some(outcome) = resolved.get(&capture_image_key(idx, image)) {
                resolved_by_url.entry(image.url.trim()).or_insert(outcome);
            }
        }
        let mut image_urls: Vec<String> = Vec::new();
        let push_url = |raw: &str, urls: &mut Vec<String>| {
            let url = raw.trim();
            if !url.is_empty()
                && (url.starts_with("http://")
                    || url.starts_with("https://")
                    || url.starts_with("data:image/"))
                && !urls.iter().any(|item| item == url)
            {
                urls.push(url.to_string());
            }
        };
        for round in &merged.rounds {
            for block in &round.answer {
                if block.kind == "image" {
                    if let Some(url) = block.url.as_deref() {
                        push_url(url, &mut image_urls);
                    }
                }
            }
            // 提问内联配图：用与合并比对同一套 Markdown 图片解析（URL 含成对括号也完整保留）。
            for target in crate::chat::question_image_targets(&round.question) {
                push_url(target.as_str(), &mut image_urls);
            }
        }
        let mut mapping: HashMap<String, String> = HashMap::new();
        let mut dropped_images: HashSet<String> = HashSet::new();
        let mut inline_data_count = 0usize;
        let mut report = CaptureReport::default();
        let mut new_inline: Vec<crate::model::ItemInlineImage> = Vec::new();
        // 本次提交实际引用了该图片的轮次：历史回答块虽已本地化同 URL，也不能吞掉本次显式失败。
        let mut incoming_image_urls: HashSet<String> = HashSet::new();
        for round in &incoming.rounds {
            for target in crate::chat::question_image_targets(&round.question) {
                let url = target.trim();
                if !url.is_empty() {
                    incoming_image_urls.insert(url.to_string());
                }
            }
            for block in &round.answer {
                if block.kind == "image"
                    && let Some(url) = block.url.as_deref().map(str::trim)
                    && !url.is_empty()
                {
                    incoming_image_urls.insert(url.to_string());
                }
            }
        }
        // 历史回答块已有同 URL 本地路径但本次成功解析出不同字节的 URL：
        // 新文件只服务于本次新增/更新轮次，回填时不得改写未变化的旧轮。
        let mut changed_image_urls: HashSet<String> = HashSet::new();
        for url in image_urls {
            let historical_locals: Vec<&str> = base
                .rounds
                .iter()
                .flat_map(|round| round.answer.iter())
                .filter(|block| {
                    block.kind == "image"
                        && block.url.as_deref().map(str::trim) == Some(url.as_str())
                })
                .filter_map(|block| block.local_path.as_deref().map(str::trim))
                .filter(|local| !local.is_empty())
                .collect();
            let mapped_before = !historical_locals.is_empty();
            let incoming_refs = incoming_image_urls.contains(url.as_str());
            let resolved = resolved_by_url.get(url.as_str()).copied();
            let current_failed = matches!(resolved, Some(Err(_)));
            let current_local = match resolved {
                Some(Ok(downloaded)) if !downloaded.fully_transparent => {
                    Some(captured_image_paths(false, downloaded).0)
                }
                _ => None,
            };
            let current_changed = incoming_refs
                && current_local
                    .as_deref()
                    .is_some_and(|local| !historical_locals.contains(&local.trim()));
            let current_local_persisted = current_local.as_deref().is_some_and(|local| {
                let local = local.trim();
                base.rounds.iter().any(|round| {
                    round.answer.iter().any(|block| {
                        block.kind == "image"
                            && block.local_path.as_deref().map(str::trim) == Some(local)
                    }) || crate::chat::question_image_targets(&round.question)
                        .iter()
                        .any(|target| target.trim() == local)
                })
            });
            if mapped_before && current_changed && !current_local_persisted {
                changed_image_urls.insert(url.clone());
            }
            // 当前显式解析失败，或本次成功解析出与历史旧路径不同的新内容且尚未落库时，
            // 不得因历史回答块已有同 URL 本地路径而跳过：前者记录失败，后者为本次新轮写独立文件。
            let historical_skip = mapped_before
                && !(incoming_refs
                    && (current_failed || (current_changed && !current_local_persisted)));
            if historical_skip || mapping.contains_key(&url) {
                continue;
            }
            match resolved_by_url.get(url.as_str()).copied() {
                Some(Ok(downloaded)) if downloaded.fully_transparent => {
                    // 全透明占位图与首存口径一致：不落盘、不进失败清单，直接从归档移除引用。
                    dropped_images.insert(url.clone());
                }
                Some(Ok(downloaded)) if !downloaded.fully_transparent => {
                    // 内联 data 图与首存共用单张/单页准入上限。
                    if url.trim().starts_with("data:") {
                        let too_big = downloaded.bytes.len() > capture::MAX_INLINE_DATA_IMAGE_BYTES;
                        let too_many = inline_data_count >= capture::MAX_INLINE_DATA_IMAGES;
                        if too_big || too_many {
                            let reason = if too_big {
                                "内联图片超过 2MB 上限，已跳过".to_string()
                            } else {
                                format!(
                                    "内联图片超过单页 {} 张上限，已跳过",
                                    capture::MAX_INLINE_DATA_IMAGES
                                )
                            };
                            report
                                .failed
                                .push(("data:image;(inline)".to_string(), reason));
                            continue;
                        }
                        inline_data_count += 1;
                    }
                    let (relative, original_rel) = captured_image_paths(false, downloaded);
                    if let Some(original_rel) = original_rel.as_deref() {
                        let original_path = located.dir.join(original_rel);
                        if let Some(parent) = original_path.parent() {
                            fs::create_dir_all(parent)?;
                        }
                        write_staged_media(&original_path, original_rel, &downloaded.bytes)?;
                    }
                    let path = located.dir.join(&relative);
                    if let Some(parent) = path.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    let bytes = downloaded
                        .render
                        .as_ref()
                        .map(|render| render.png.as_slice())
                        .unwrap_or(downloaded.bytes.as_slice());
                    write_staged_media(&path, &relative, bytes)?;
                    let (display_w, display_h) = downloaded
                        .render
                        .as_ref()
                        .map(|render| (render.width, render.height))
                        .unwrap_or((downloaded.width, downloaded.height));
                    mapping.insert(url.clone(), relative.clone());
                    if !new_inline.iter().any(|img| img.path == relative) {
                        new_inline.push(crate::model::ItemInlineImage {
                            path: relative,
                            width: display_w,
                            height: display_h,
                        });
                    }
                }
                Some(Err(reason)) => {
                    // 失败的 data: 图没有可回退的远程地址，直接移除引用避免把无效 data URL 写进正文。
                    if url.starts_with("data:") {
                        dropped_images.insert(url.clone());
                    }
                    report.failed.push((url.clone(), reason.clone()));
                }
                _ => {}
            }
        }
        // 全归档回填只应影响本次新增/更新轮次；同 URL 字节变化产生的新映射不得改写未变化的旧轮。
        let untouched_old_rounds: Vec<Option<crate::chat::ChatRound>> = merged
            .rounds
            .iter()
            .map(|round| base.rounds.iter().find(|old| *old == round).cloned())
            .collect();
        let old_safe_mapping: HashMap<String, String> = mapping
            .iter()
            .filter(|(url, _)| !changed_image_urls.contains(url.as_str()))
            .map(|(url, local)| (url.clone(), local.clone()))
            .collect();
        crate::chat::apply_image_mapping(&mut merged, &mapping, &dropped_images);
        if !changed_image_urls.is_empty() {
            for (round, untouched_old) in merged.rounds.iter_mut().zip(untouched_old_rounds) {
                if let Some(mut old) = untouched_old {
                    crate::chat::apply_image_mapping_to_round(
                        &mut old,
                        &old_safe_mapping,
                        &dropped_images,
                    );
                    *round = old;
                }
            }
        }
        let new_markdown = crate::article::scrub_share_token_urls_in_text(
            &crate::chat::render_markdown(&merged),
        );
        if appended == 0 && mapping.is_empty() && new_markdown == old_markdown {
            let warnings = self.apply_duplicate_article_meta_locked(existing, payload)?;
            progress(ImportProgress {
                done: 1,
                total: 1,
                current: item.title.clone(),
                duplicates: 1,
                failed: 0,
            });
            return Ok(CaptureReport {
                duplicates: 1,
                items: vec![existing.clone()],
                warnings,
                ..Default::default()
            });
        }
        crate::recapture::backup_article_before_overwrite(&located.dir)?;
        crate::sync::mark_dirty_id(self, existing)?;
        atomic_write(&files_dir.join("content.md"), new_markdown.as_bytes())?;
        if !item.highlights.is_empty() {
            reanchor_highlights(&old_markdown, &new_markdown, &mut item.highlights);
        }
        let text = crate::chat::plain_text(&merged);
        item.chat = Some(merged);
        item.title = title;
        item.sha256 = hex_lower(&Sha256::digest(new_markdown.as_bytes()));
        item.bytes = new_markdown.len() as u64;
        item.excerpt = clean_option(Some(
            article::truncate_utf8(&text, 200).replace('\n', " ").as_str(),
        ))
        .map(|s| crate::article::scrub_share_token_urls_in_text(&s));
        item.reading_min = estimate_reading_min(&text);
        item.source_url = clean_option(Some(normalized_source.as_str()));
        for image in new_inline {
            if !item.inline_images.iter().any(|saved| saved.path == image.path) {
                item.inline_images.push(image);
            }
        }
        for tag in normalize_tags(&payload.tags) {
            if !item.tags.contains(&tag) {
                item.tags.push(tag);
            }
        }
        let folders =
            self.valid_capture_folders_with_warnings(&payload.folders, &mut report.warnings)?;
        for folder in folders {
            if !item.folders.contains(&folder) {
                item.folders.push(folder);
            }
        }
        let note = payload.note.trim();
        merge_note_text(&mut item.note, note);
        if item.status == ItemStatus::Inbox && !item.folders.is_empty() {
            item.status = ItemStatus::Filed;
        }
        if let Some(author) = clean_option(payload.source.author.as_deref()) {
            item.author = Some(author);
        }
        if let Some(published) = clean_option(payload.source.published_at.as_deref()) {
            item.published_at = Some(published);
        }
        // 续存新增失败项并入既有 failed_images（去重、稳定顺序），并重新允许提示。
        if !report.failed.is_empty() {
            let mut failed_pairs: Vec<(String, String)> = item
                .failed_images
                .iter()
                .map(|url| (url.clone(), String::new()))
                .collect();
            failed_pairs.extend(report.failed.iter().cloned());
            item.failed_images = capture::unique_failed_image_urls(&failed_pairs);
            item.failed_images_dismissed = false;
        }
        crate::model::scrub_public_item_fields(&mut item);
        let was_dirty = self.mark_dirty()?;
        write_item_json(&located.dir, &item)?;
        let db = self.db()?;
        db.update_article_body(&item.id, &new_markdown)?;
        db.update_fields(&item, false)?;
        // 与首存/重抓一致：刷新正文配图派生槽位与缓存标记，避免漏掉续存新增的图片。
        let slots = crate::clip_images::article_image_slots(&item, Some(&new_markdown));
        db.replace_clip_article_rows(&item.id, &slots)?;
        drop(db);
        self.finish_mutation(was_dirty)?;
        crate::sync::record_content_changed(self, &located.dir)?;
        progress(ImportProgress {
            done: 1,
            total: 1,
            current: item.title.clone(),
            duplicates: 0,
            failed: report.failed.len(),
        });
        Ok(CaptureReport {
            accepted: 1,
            failed: report.failed,
            items: vec![existing.clone()],
            warnings: report.warnings,
            ..Default::default()
        })
    }

    /// 同范围 AI 对话查重：规范化来源、平台、保存范围与最终正文哈希全部一致才算重复。
    /// 不同范围（整场/选轮/单轮/仅回答/划选）永不互相去重或替换。
    fn find_chat_duplicate(
        &self,
        source_url_norm: &str,
        sha256: &str,
        chat: &crate::chat::ChatArchive,
    ) -> Result<Option<ItemId>> {
        if source_url_norm.is_empty() || sha256.is_empty() {
            return Ok(None);
        }
        let candidates = self.db()?.article_ids_by_source_url(source_url_norm)?;
        for candidate in candidates {
            let Ok(located) = self.locate(&candidate) else {
                continue;
            };
            if located.trashed {
                continue;
            }
            let Ok(existing) = read_item_json(&located.dir) else {
                continue;
            };
            if existing.sha256 != sha256 {
                continue;
            }
            if existing.chat.as_ref().is_some_and(|old| {
                old.platform == chat.platform && old.scope == chat.scope
            }) {
                return Ok(Some(candidate));
            }
        }
        Ok(None)
    }

    /// 普通文章查重：规范化 URL + 正文哈希，排除 AI 对话条目；沿用原有契约含回收站候选。
    fn find_plain_article_duplicate(
        &self,
        source_url_norm: &str,
        sha256: &str,
    ) -> Result<Option<ItemId>> {
        if source_url_norm.is_empty() || sha256.is_empty() {
            return Ok(None);
        }
        let candidates = self
            .db()?
            .article_ids_by_source_url_and_sha(source_url_norm, sha256)?;
        for candidate in candidates {
            let Ok(located) = self.locate(&candidate) else {
                continue;
            };
            let Ok(existing) = read_item_json(&located.dir) else {
                continue;
            };
            if existing.chat.is_none() {
                return Ok(Some(candidate));
            }
        }
        Ok(None)
    }

    /// 普通文章强制重抓兜底：按来源 URL 匹配普通条目（跳过 AI 对话），保留回收站候选供恢复提示。
    fn find_plain_article_by_source_url(&self, source_url_norm: &str) -> Result<Option<ItemId>> {
        if source_url_norm.is_empty() {
            return Ok(None);
        }
        let candidates = self.db()?.article_ids_by_source_url(source_url_norm)?;
        for candidate in candidates {
            let Ok(located) = self.locate(&candidate) else {
                continue;
            };
            let Ok(existing) = read_item_json(&located.dir) else {
                continue;
            };
            if existing.chat.is_none() {
                return Ok(Some(candidate));
            }
        }
        Ok(None)
    }

    fn capture_article(
        &self,
        payload: &CapturePayload,
        resolved: &HashMap<String, DownloadResult>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport> {
        self.capture_article_inner(payload, resolved, progress, false)
    }

    fn capture_article_inner(
        &self,
        payload: &CapturePayload,
        resolved: &HashMap<String, DownloadResult>,
        progress: &mut dyn FnMut(ImportProgress),
        force_new: bool,
    ) -> Result<CaptureReport> {
        let article = payload
            .article
            .as_ref()
            .ok_or_else(|| CoreError::Unsupported("文章捕获缺少 article".to_string()))?;

        if let Some(chat) = article.chat.as_ref() {
            chat.validate()
                .map_err(|code| CoreError::Unsupported(format!("对话归档无效：{code}")))?;
        }
        let source_url = payload.source.url.trim();
        let markdown_sha = hex_lower(&Sha256::digest(crate::article::scrub_share_token_urls_in_text(&article.markdown).as_bytes()));
        // AI 对话以规范化对话 URL（去 query/hash/尾斜杠）作为续存匹配键与条目来源。
        let chat_source_url = article.chat.as_ref().map(|chat| {
            let raw = if chat.source_url.trim().is_empty() {
                source_url
            } else {
                chat.source_url.trim()
            };
            crate::chat::normalize_source_url(raw)
        });
        let source_url_norm = match &chat_source_url {
            Some(norm) => norm.clone(),
            None => article::normalize_url(Some(source_url)),
        };
        let (stored_source_url, source_warning) =
            resolve_article_source_url(source_url, chat_source_url.as_deref());
        // 同对话 URL 原地续存：仅整场归档参与，优先匹配已存在的整场对话条目。
        if let Some(chat) = article.chat.as_ref()
            && chat.scope == "whole"
        {
            let candidates = self.db()?.article_ids_by_source_url(&source_url_norm)?;
            for candidate in candidates {
                let located = self.locate(&candidate)?;
                if located.trashed {
                    continue;
                }
                let existing = read_item_json(&located.dir)?;
                if existing.chat.as_ref().is_some_and(|old| {
                    old.scope == "whole" && old.platform == chat.platform
                }) {
                    return self.merge_chat_article(&candidate, payload, resolved, progress);
                }
            }
        }
        let title = {
            let from_source = payload.source.title.trim();
            if from_source.is_empty() {
                article::first_heading(&crate::article::scrub_share_token_urls_in_text(&article.markdown))
                    .unwrap_or_else(|| "未命名文章".to_string())
            } else {
                from_source.to_string()
            }
        };

        if !force_new {
            let mut duplicate = if let Some(chat) = article.chat.as_ref() {
                // AI 对话按「平台 + 保存范围 + 来源 + 最终正文哈希」查重：
                // 整场只匹配整场，单答/问答/选轮/划选互不吞并，同范围重存沿用重复契约。
                let chat_sha = predicted_chat_markdown_sha(
                    chat,
                    payload,
                    resolved,
                    chat_source_url.as_deref(),
                );
                self.find_chat_duplicate(&source_url_norm, &chat_sha, chat)?
            } else {
                self.find_plain_article_duplicate(&source_url_norm, &markdown_sha)?
            };
            // 强制重抓按来源 URL 兜底：页面内容变了也要原地覆盖已有文章，而不是新建条目。
            // AI 对话永不进入普通文章重抓覆盖路径。
            if duplicate.is_none() && payload.refresh && article.chat.is_none() {
                duplicate = self.find_plain_article_by_source_url(&source_url_norm)?;
            }
            if let Some(existing) = duplicate {
                if payload.refresh && article.chat.is_none() {
                    return self.refresh_duplicate_article(&existing, payload, resolved, progress);
                }
                let mut warnings =
                    self.apply_duplicate_article_meta_locked(&existing, payload)?;
                if let Some(warning) = source_warning.as_ref() {
                    push_capture_warning(&mut warnings, warning.clone());
                }
                progress(ImportProgress {
                    done: 1,
                    total: 1,
                    current: title,
                    duplicates: 1,
                    failed: 0,
                });
                return Ok(CaptureReport {
                    duplicates: 1,
                    items: vec![existing],
                    warnings,
                    ..Default::default()
                });
            }
        }

        let tags = normalize_tags(&payload.tags);
        let mut report = CaptureReport::default();
        if let Some(warning) = source_warning.as_ref() {
            push_capture_warning(&mut report.warnings, warning.clone());
        }
        let folders =
            self.valid_capture_folders_with_warnings(&payload.folders, &mut report.warnings)?;
        let note = payload.note.trim().to_string();

        let id = new_id("cap");
        let added_at = now_ms();
        let staged = StagedItem::new(&self.meta_dir, &id, "article-capture")?;
        let final_dir = item_dir(&self.root, added_at, &id);
        let mut mapping: HashMap<String, String> = HashMap::new();
        let mut cover: Option<(String, u32, u32, Vec<String>)> = None;
        let mut moved = false;
        let mut article_for_closure = article.clone();
        article_for_closure.markdown =
            crate::article::scrub_share_token_urls_in_text(&article.markdown);
        article_for_closure.text =
            crate::article::scrub_share_token_urls_in_text(&article.text);
        if let Some(chat) = article_for_closure.chat.as_mut() {
            crate::chat::scrub_chat_archive(chat);
        }

        let result = (|| -> Result<()> {
            let staging = staged.payload();
            fs::create_dir_all(staging.join("files"))?;
            // 站点图标尽力保存：解码或写入失败都不影响文章入库。
            let site_icon = payload
                .site_icon
                .as_deref()
                .and_then(capture::decode_site_icon)
                .and_then(|bytes| {
                    let path = staging.join("files").join("site-icon.png");
                    atomic_write(&path, &bytes)
                        .ok()
                        .map(|_| "files/site-icon.png".to_string())
                });
            let author_avatar = payload
                .author_avatar
                .as_deref()
                .and_then(capture::decode_author_avatar)
                .and_then(|bytes| {
                    let path = staging.join("files").join("avatar.png");
                    atomic_write(&path, &bytes)
                        .ok()
                        .map(|_| "files/avatar.png".to_string())
                });
            // 内联图片的真实像素尺寸：阅读器据此预留版位，避免图片解码后跳页。
            let mut inline_images: Vec<crate::model::ItemInlineImage> = Vec::new();
            let mut inline_data_count = 0usize;
            // 全透明占位图：不落盘、不进映射，正文里的引用也要删掉，避免留下空框。
            let mut dropped_images: HashSet<String> = HashSet::new();
            let video_payloads = payload.effective_videos();
            let poster_urls = video_poster_urls(&video_payloads);
            let mut poster_bytes: HashMap<String, capture::DownloadedImage> = HashMap::new();
            // 同一内容只落盘一次：封面、快照重复图按 SHA 复用首个文件。
            let mut saved_images_by_sha: HashMap<String, (String, u32, u32)> = HashMap::new();
            // 视频封面只在与本次已落盘图片同一 URL 且同一内容时复用，避免另存一份重复字节。
            let mut saved_image_urls: HashMap<String, (String, u32, u32, String)> = HashMap::new();
            let mut cover_exif: Option<crate::model::ItemExif> = None;
            let mut fallback_exif: Option<crate::model::ItemExif> = None;
            for (idx, image) in payload.images.iter().enumerate() {
                let key = capture_image_key(idx, image);
                let outcome = resolved
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| Err("missing_image".to_string()));
                match outcome {
                    Ok(downloaded) => {
                        // 透明占位图静默跳过：它不是下载失败，不该出现在「未本地化图」提示里。
                        if downloaded.fully_transparent {
                            if article_for_closure.require_all_images {
                                report.failed.push((image.url.clone(), "配图没有有效内容".to_owned()));
                            }
                            add_capture_dropped_url(&mut dropped_images, source_url, &image.url);
                            for fallback in &image.fallback_urls {
                                let fallback = fallback.trim();
                                if !fallback.is_empty() && fallback != image.url.trim() {
                                    add_capture_dropped_url(&mut dropped_images, source_url, fallback);
                                }
                            }
                            continue;
                        }
                        // 扩展把内联 <svg> 栅格化成 data:image PNG 随正文传回；
                        // 落盘前设单张与单页上限，超限跳过并记入捕获报告。
                        if image.url.trim().starts_with("data:") {
                            let too_big =
                                downloaded.bytes.len() > capture::MAX_INLINE_DATA_IMAGE_BYTES;
                            let too_many =
                                inline_data_count >= capture::MAX_INLINE_DATA_IMAGES;
                            if too_big || too_many {
                                let reason = if too_big {
                                    "内联图片超过 2MB 上限，已跳过".to_string()
                                } else {
                                    format!(
                                        "内联图片超过单页 {} 张上限，已跳过",
                                        capture::MAX_INLINE_DATA_IMAGES
                                    )
                                };
                                report
                                    .failed
                                    .push(("data:image;(inline)".to_string(), reason));
                                continue;
                            }
                            inline_data_count += 1;
                        }
                        if let Some(exif) = image.exif.as_ref() {
                            let converted = crate::model::ItemExif::from_api(exif);
                            if !converted.is_empty() {
                                if image.role.eq_ignore_ascii_case("cover") && cover_exif.is_none() {
                                    cover_exif = Some(converted.clone());
                                }
                                fallback_exif.get_or_insert(converted);
                            }
                        }
                        // 视频专属封面借道浏览器取字节：正文没以图片语法引用时不留冗余文件。
                        if let Some((raw_key, normalized_key)) =
                            matched_poster_keys(&poster_urls, &image.url)
                        {
                            poster_bytes.insert(raw_key, downloaded.clone());
                            if !normalized_key.is_empty() {
                                poster_bytes.insert(normalized_key, downloaded.clone());
                            }
                            if !image.role.eq_ignore_ascii_case("cover")
                                && !markdown_references_image(
                                    &article_for_closure.markdown,
                                    &image.url,
                                )
                            {
                                continue;
                            }
                        }
                        let is_cover = image.role.eq_ignore_ascii_case("cover") && cover.is_none();
                        // 快照或不同 URL 变体抓到同一字节时不重复保存，直接映射到首个文件。
                        if let Some((existing_rel, width, height)) =
                            saved_images_by_sha.get(&downloaded.sha256).cloned()
                        {
                            add_capture_mapping(&mut mapping, source_url, &image.url, &existing_rel);
                            for fallback in &image.fallback_urls {
                                let fallback = fallback.trim();
                                if !fallback.is_empty() && fallback != image.url.trim() {
                                    add_capture_mapping(
                                        &mut mapping,
                                        source_url,
                                        fallback,
                                        &existing_rel,
                                    );
                                }
                            }
                            if is_cover && cover.is_none() {
                                cover = Some((existing_rel.clone(), width, height, downloaded.palette.clone()));
                            }
                            record_saved_image_url(
                                &mut saved_image_urls,
                                source_url,
                                &image.url,
                                &existing_rel,
                                width,
                                height,
                                &downloaded.sha256,
                            );
                            for fallback in &image.fallback_urls {
                                let fallback = fallback.trim();
                                if !fallback.is_empty() && fallback != image.url.trim() {
                                    record_saved_image_url(
                                        &mut saved_image_urls,
                                        source_url,
                                        fallback,
                                        &existing_rel,
                                        width,
                                        height,
                                        &downloaded.sha256,
                                    );
                                }
                            }
                            continue;
                        }
                        let (relative, original_rel) = captured_image_paths(is_cover, &downloaded);
                        if let Some(original_rel) = original_rel.as_deref() {
                            // 派生 PNG 供展示；原文件按原扩展名另存，保留数据真相。
                            let original_path = staging.join(original_rel);
                            if !original_path.is_file() {
                                atomic_write(&original_path, &downloaded.bytes)?;
                            }
                        }
                        let path = staging.join(&relative);
                        if !path.is_file() {
                            let bytes = downloaded
                                .render
                                .as_ref()
                                .map(|render| render.png.as_slice())
                                .unwrap_or(downloaded.bytes.as_slice());
                            atomic_write(&path, bytes)?;
                        }
                        let (display_w, display_h) = downloaded
                            .render
                            .as_ref()
                            .map(|render| (render.width, render.height))
                            .unwrap_or((downloaded.width, downloaded.height));
                        saved_images_by_sha
                            .entry(downloaded.sha256.clone())
                            .or_insert_with(|| (relative.clone(), display_w, display_h));
                        record_saved_image_url(
                            &mut saved_image_urls,
                            source_url,
                            &image.url,
                            &relative,
                            display_w,
                            display_h,
                            &downloaded.sha256,
                        );
                        add_capture_mapping(&mut mapping, source_url, &image.url, &relative);
                        for fallback in &image.fallback_urls {
                            let fallback = fallback.trim();
                            if !fallback.is_empty() && fallback != image.url.trim() {
                                add_capture_mapping(&mut mapping, source_url, fallback, &relative);
                                record_saved_image_url(
                                    &mut saved_image_urls,
                                    source_url,
                                    fallback,
                                    &relative,
                                    display_w,
                                    display_h,
                                    &downloaded.sha256,
                                );
                            }
                        }
                        // 正文引用到的图（含被正文引用的封面）写入尺寸表；仅作列表封面的图
                        // 已由 item.cover 记录，不重复混进 inline_images。
                        let keep_inline = !is_cover
                            || cover_referenced_in_markdown(
                                &article_for_closure.markdown,
                                image,
                            );
                        if keep_inline && !inline_images.iter().any(|saved| saved.path == relative) {
                            inline_images.push(crate::model::ItemInlineImage {
                                path: relative.clone(),
                                width: display_w,
                                height: display_h,
                            });
                        }
                        if is_cover && cover.is_none() {
                            cover = Some((
                                relative,
                                display_w,
                                display_h,
                                downloaded.palette.clone(),
                            ));
                        }
                    }
                    Err(reason) => report.failed.push((image.url.clone(), reason)),
                }
            }
            // 快照样式背景图缺失只影响快照外观，不进入「正文未本地化」失败清单。
            capture::drop_snapshot_only_failures(&payload.images, &mut report.failed);
            ensure_article_images_complete(&article_for_closure, &report)?;

            let template = article_for_closure.template.clone().map(|mut template| {
                template.rewrite_images(&mapping, &dropped_images);
                template
            });
            let rewritten = article::rewrite_markdown_urls(&article_for_closure.markdown, &mapping);
            // 被拒的全透明占位图没有本地映射，对应的正文图片引用直接删除。
            let rewritten = article::strip_markdown_image_urls(&rewritten, &dropped_images);
            let rewritten = capture::localize_quote_avatars(staging, &rewritten, &article_for_closure.quote_avatars);
            let prepared = prepare_videos(
                staging,
                &video_payloads,
                source_url,
                &poster_bytes,
                resolved,
                &rewritten,
                &saved_image_urls,
            )?;
            // AI 对话：结构化归档是排版真相源，核心统一按稳定规则重渲染 Markdown，
            // 并把图片本地路径回填到结构化块与提问内联图引用。
            let chat_mapped = article_for_closure.chat.as_ref().map(|chat| {
                let mut mapped = chat.clone();
                crate::chat::apply_image_mapping(&mut mapped, &mapping, &dropped_images);
                if let Some(canonical) = chat_source_url.as_deref() {
                    mapped.source_url = canonical.to_string();
                }
                crate::chat::scrub_chat_archive(&mut mapped);
                mapped
            });
            let rewritten = match &chat_mapped {
                Some(chat) => crate::chat::render_markdown(chat),
                None => prepared.markdown.clone(),
            };
            let rewritten = crate::article::scrub_share_token_urls_in_text(&rewritten);
            // 来源没有正文 HTML（提取失败、旧版扩展或平台未生成快照）时，
            // 不再把 Markdown 临时转成的替身页冒充网页快照，直接不落盘 snapshot.html，
            // 桌面端会自动只呈现「纯净阅读」。带完整 HTML 的网页照常落盘，行为不变。
            let has_source_html = !article_for_closure.html.trim().is_empty();
            let raw_html = if has_source_html {
                article_for_closure.html.clone()
            } else {
                String::new()
            };
            let snapshot = if !has_source_html {
                String::new()
            } else if crate::snapshot::is_full_document(&raw_html) {
                crate::snapshot::sanitize(&raw_html, source_url, &mapping)
            } else {
                article::sanitize_html(&raw_html, source_url, &mapping)
            };
            let text = match &chat_mapped {
                Some(chat) => crate::chat::plain_text(chat),
                None if article_for_closure.text.trim().is_empty() => article::plain_text(&rewritten),
                None => article_for_closure.text.clone(),
            };
            let reading_min = if article_for_closure.reading_min > 0 {
                article_for_closure.reading_min
            } else {
                estimate_reading_min(&text)
            };
            let excerpt = clean_option(payload.source.excerpt.as_deref()).or_else(|| {
                let excerpt = article::truncate_utf8(&text, 200).replace('\n', " ");
                clean_option(Some(&excerpt))
            })
            .map(|s| crate::article::scrub_share_token_urls_in_text(&s));
            let (width, height, palette, cover_rel, cover_derived) = match &cover {
                Some((relative, width, height, palette)) => {
                    (*width, *height, palette.clone(), Some(relative.clone()), false)
                }
                None => match &prepared.first_poster {
                    // 文章本身没有配图封面：用第 1 个视频封面补列表卡片，视频封面仍独立。
                    Some(poster) => {
                        let (relative, width, height, palette) =
                            poster_as_cover(staging, poster)?;
                        (width, height, palette, Some(relative), true)
                    }
                    None => (0, 0, Vec::new(), None, false),
                },
            };
            // 内联 data 图的超限跳过只留在捕获报告里，不当成「外链图片未本地化」。
            let failed_images = capture::unique_failed_image_urls(&report.failed);
            let markdown_sha = if chat_mapped.is_some() {
                hex_lower(&Sha256::digest(rewritten.as_bytes()))
            } else {
                markdown_sha
            };

            let item_source_open_url = crate::article::resolve_source_open_url(
                payload.source.private_url.as_deref(),
                stored_source_url.as_deref().unwrap_or(""),
            );
            let mut item = ItemJson {
                schema_version: crate::model::ITEM_SCHEMA_VERSION,
                id: id.clone(),
                title: title.clone(),
                note: note.clone(),
                tags: tags.clone(),
                status: initial_status(&folders),
                folders: folders.clone(),
                favorite: false,
                kind: ItemKind::Article,
                added_at: ms_to_rfc3339(added_at),
                original_filename: "content.md".to_string(),
                ext: "md".to_string(),
                bytes: rewritten.len() as u64,
                width,
                height,
                sha256: markdown_sha.clone(),
                palette,
                palette_version: palette::VERSION,
                source_path: None,
                source_url: stored_source_url.clone(),
                source_open_url: item_source_open_url,
                author: clean_option(payload.source.author.as_deref()),
                published_at: clean_option(payload.source.published_at.as_deref()),
                excerpt,
                reading_min,
                duration_ms: prepared
                    .videos
                    .first()
                    .map(|video| video.duration_ms)
                    .unwrap_or(0),
                platform: prepared
                    .videos
                    .first()
                    .map(|video| video.platform.clone())
                    .filter(|platform| !platform.trim().is_empty()),
                media_url: prepared
                    .videos
                    .first()
                    .and_then(|video| video.media_url.clone()),
                expected_bytes: prepared
                    .videos
                    .first()
                    .and_then(|video| video.expected_bytes),
                video_file: None,
                videos: prepared.videos,
                cover: cover_rel,
                cover_derived,
                inline_images,
                image_widths: std::collections::BTreeMap::new(),
                site_icon,
                author_avatar,
                render: None,
                read: false,
                read_progress: 0.0,
                highlights: Vec::new(),
                image_notes: Vec::new(),
                video_notes: Vec::new(),
                failed_images,
                failed_images_dismissed: false,
                deleted_at: None,
                exif: cover_exif.or(fallback_exif),
                quiet_doc: None,
                rating: 0,
                sources: Vec::new(),
                template,
                chat: chat_mapped,
                is_live_photo: false,
                live_photo_video: None,
                updated_at: None,
                rev: 0,
                extra: Default::default(),
            };

            crate::model::scrub_public_item_fields(&mut item);
            atomic_write(
                &staging.join("files").join("content.md"),
                rewritten.as_bytes(),
            )?;
            if !snapshot.trim().is_empty() {
                atomic_write(
                    &staging.join("files").join("snapshot.html"),
                    snapshot.as_bytes(),
                )?;
            }
            write_item_json(staging, &item)?;
            crate::sync::mark_dirty_id(self, &id)?;
            if let Some(parent) = final_dir.parent() {
                fs::create_dir_all(parent)?;
            }
            if final_dir.exists() {
                return Err(CoreError::Locked(format!(
                    "条目目录已存在：{}",
                    final_dir.display()
                )));
            }
            staged.publish(&final_dir)?;
            moved = true;
            let index_text = article::index_text(&rewritten);
            let db = self.db()?;
            db.upsert(&item, false, Some(&index_text))?;
            let slots = crate::clip_images::article_image_slots(&item, Some(&rewritten));
            db.replace_clip_article_rows(&item.id, &slots)?;
            report.accepted = 1;
            report.items.push(id.clone());
            Ok(())
        })();

        if result.is_err() {
            if moved {
                let _ = fs::remove_dir_all(&final_dir);
            }
        }
        result?;
        crate::sync::record_created(self, &final_dir)?;

        progress(ImportProgress {
            done: 1,
            total: 1,
            current: title,
            duplicates: 0,
            failed: report.failed.len(),
        });
        Ok(report)
    }
}

/// 视频专属封面的落盘结果。
struct VideoPoster {
    relative: String,
    width: u32,
    height: u32,
    palette: Vec<String>,
}

/// 视频载荷处理结果：本地封面、`ItemVideo` 列表与重写后的正文。
struct PreparedVideos {
    videos: Vec<crate::api::ItemVideo>,
    first_poster: Option<VideoPoster>,
    markdown: String,
}

/// 解码 canvas 截帧 base64（`data:image/...;base64,` 或裸串）；超限或非图片返回 `None`。
fn decode_video_poster_data(raw: &str) -> Option<capture::DownloadedImage> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > crate::api::MAX_VIDEO_POSTER_DATA_CHARS {
        return None;
    }
    let decoded = capture::decode_inline_base64(raw).ok()?;
    (decoded.bytes.len() <= crate::api::MAX_VIDEO_POSTER_BYTES && !decoded.fully_transparent)
        .then_some(decoded)
}

/// 在写事务之外准备浏览器未提供的封面。
fn resolve_video_poster_fallbacks(
    payload: &CapturePayload,
    resolved: &mut HashMap<String, DownloadResult>,
) {
    for video in payload.effective_videos() {
        let Some(url) = video.poster.as_deref().map(str::trim) else {
            continue;
        };
        if video.poster_data_base64.as_deref().and_then(decode_video_poster_data).is_some() {
            continue;
        }
        let normalized_url = article::normalize_url(Some(url));
        let borrowed = payload.images.iter().enumerate().any(|(index, image)| {
            (image.url.trim() == url || article::normalize_url(Some(image.url.trim())) == normalized_url)
                && resolved.get(&capture_image_key(index, image))
                    .is_some_and(|outcome| outcome.as_ref().is_ok_and(|image| !image.fully_transparent))
        });
        if !borrowed && crate::net::is_public_http_url(url) {
            resolved.entry(format!("video-poster:{url}")).or_insert_with(|| {
                let referer = capture::effective_referer(url, Some(payload.source.url.trim()));
                capture::download_image(url, referer.as_deref())
            });
        }
    }
}

/// 按优先级取视频封面：canvas 截帧、浏览器图片、已下载的直连封面。
fn resolve_video_poster(
    payload: &crate::api::AttachedVideoPayload,
    poster_bytes: &HashMap<String, capture::DownloadedImage>,
    resolved: &HashMap<String, DownloadResult>,
) -> Option<capture::DownloadedImage> {
    if let Some(image) = payload
        .poster_data_base64
        .as_deref()
        .and_then(decode_video_poster_data)
    {
        return Some(image);
    }
    let poster_url = payload
        .poster
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())?;
    if let Some(image) = poster_bytes.get(poster_url) {
        return Some(image.clone());
    }
    let normalized = article::normalize_url(Some(poster_url));
    if let Some(image) = poster_bytes.get(&normalized) {
        return Some(image.clone());
    }
    resolved.get(&format!("video-poster:{poster_url}"))?.as_ref().ok().cloned()
}

/// 把视频封面写进 `files/videos/<vid>.<ext>`，并把正文里的 `<video>` poster 改成本地路径。
fn prepare_videos(
    dir: &Path,
    payloads: &[crate::api::AttachedVideoPayload],
    source_url: &str,
    poster_bytes: &HashMap<String, capture::DownloadedImage>,
    resolved: &HashMap<String, DownloadResult>,
    markdown: &str,
    saved_image_urls: &HashMap<String, (String, u32, u32, String)>,
) -> Result<PreparedVideos> {
    let mut videos = Vec::new();
    let mut first_poster: Option<VideoPoster> = None;
    let mut markdown = markdown.to_string();
    for (index, payload) in payloads.iter().enumerate() {
        let id = payload.normalized_id(index);
        let raw_page_url = {
            let page = payload.page_url.trim();
            if page.is_empty() { source_url } else { page }
        };
        let cleaned_page_url = crate::article::clean_source_url(raw_page_url);
        let page_url = if cleaned_page_url.is_empty() {
            raw_page_url.to_string()
        } else {
            cleaned_page_url
        };
        let poster = resolve_video_poster(payload, poster_bytes, resolved).map(
            |image| -> (VideoPoster, Option<Vec<u8>>) {
                // 同一封面 URL 且同一内容已作为文章封面/配图落盘时直接复用，不再复制一份。
                let reused = payload
                    .poster
                    .as_deref()
                    .map(str::trim)
                    .filter(|url| !url.is_empty())
                    .and_then(|url| lookup_saved_image_url(saved_image_urls, url))
                    .filter(|(_, _, _, sha)| sha == &image.sha256);
                if let Some((relative, width, height, _)) = reused {
                    return (
                        VideoPoster {
                            relative,
                            width,
                            height,
                            palette: image.palette.clone(),
                        },
                        None,
                    );
                }
                let (relative, bytes, width, height) = match &image.render {
                    Some(render) => (
                        format!("files/videos/{id}.png"),
                        render.png.as_slice(),
                        render.width,
                        render.height,
                    ),
                    None => (
                        format!("files/videos/{id}.{}", image.ext),
                        image.bytes.as_slice(),
                        image.width,
                        image.height,
                    ),
                };
                (
                    VideoPoster { relative, width, height, palette: image.palette.clone() },
                    Some(bytes.to_vec()),
                )
            },
        );
        let poster = match poster {
            Some((poster, bytes)) => {
                if let Some(bytes) = bytes {
                    let path = dir.join(&poster.relative);
                    if let Some(parent) = path.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    // 本次抓到的封面必须覆盖旧派生文件，避免「新尺寸配旧图」。
                    atomic_write(&path, &bytes)?;
                }
                markdown = article::rewrite_video_poster(&markdown, &id, &poster.relative);
                Some(poster)
            }
            None => None,
        };
        let platform = payload
            .platform
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| crate::video::detect_platform(&page_url))
            .unwrap_or_else(|| "generic".to_string());
        let width = payload.width.filter(|value| *value > 0).unwrap_or_else(|| poster.as_ref().map(|p| p.width).unwrap_or(0));
        let height = payload.height.filter(|value| *value > 0).unwrap_or_else(|| poster.as_ref().map(|p| p.height).unwrap_or(0));
        if first_poster.is_none()
            && let Some(poster) = &poster
        {
            first_poster = Some(VideoPoster {
                relative: poster.relative.clone(),
                width: poster.width,
                height: poster.height,
                palette: poster.palette.clone(),
            });
        }
        videos.push(crate::api::ItemVideo {
            id,
            source_key: payload
                .source_key
                .as_deref()
                .map(str::trim)
                .filter(|key| !key.is_empty())
                .map(ToOwned::to_owned),
            page_url,
            media_url: payload.media_url.clone(),
            platform,
            poster: poster.as_ref().map(|p| p.relative.clone()),
            file: None,
            duration_ms: payload.duration_ms.unwrap_or(0),
            width,
            height,
            bytes: 0,
            content_sha256: None,
            content_bytes: None,
            expected_bytes: payload.expected_bytes,
            is_gif: payload.is_gif,
        });
    }
    // 旧版本仍读 video.json：保留首条视频载荷，但公开 page_url 同样先清洗掉分享 token。
    if let Some(first) = payloads.first() {
        let mut first_clean = first.clone();
        let raw_page = {
            let page = first.page_url.trim();
            if page.is_empty() { source_url } else { page }
        };
        let cleaned = crate::article::clean_source_url(raw_page);
        first_clean.page_url = if cleaned.is_empty() { raw_page.to_string() } else { cleaned };
        crate::util::atomic_write_json(&dir.join("video.json"), &first_clean)?;
    }
    Ok(PreparedVideos {
        videos,
        first_poster,
        markdown,
    })
}

fn nonempty_trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn video_identity_url(url: &str) -> String {
    let url = url.trim();
    let normalized = article::normalize_url(Some(url));
    if normalized.is_empty() { url.to_string() } else { normalized }
}

/// 两个视频是否指向同一来源：优先稳定 source_key；旧条目没有 key 时回退规范化 media_url。
/// 两边都没有可确认身份时返回 false，绝不按出场顺序猜测。
fn video_identity_matches(payload: &crate::api::AttachedVideoPayload, existing: &crate::api::ItemVideo) -> bool {
    if let (Some(a), Some(b)) = (
        nonempty_trimmed(payload.source_key.as_deref()),
        nonempty_trimmed(existing.source_key.as_deref()),
    ) {
        return a == b;
    }
    match (
        nonempty_trimmed(payload.media_url.as_deref()),
        nonempty_trimmed(existing.media_url.as_deref()),
    ) {
        (Some(a), Some(b)) => video_identity_url(a) == video_identity_url(b),
        _ => false,
    }
}

fn legacy_video_identity_matches(item: &ItemJson, video: &crate::api::ItemVideo) -> bool {
    match (
        nonempty_trimmed(video.media_url.as_deref()),
        nonempty_trimmed(item.media_url.as_deref()),
    ) {
        (Some(a), Some(b)) => video_identity_url(a) == video_identity_url(b),
        _ => false,
    }
}

/// 为本次重抓的视频载荷分配条目内 ID：
/// - 与旧视频按稳定身份匹配上的沿用旧 ID（文件、封面、video_notes 继续归属原视频）；
/// - 未匹配的新视频若与任一旧 ID 冲突，分配新的 `vN`，并同步改写正文标签；
/// - 未匹配的旧视频保持原 ID 与资源，由 carry_over 作为旧版资源保留。
fn remap_video_payload_ids(
    item: &ItemJson,
    payloads: &[crate::api::AttachedVideoPayload],
    markdown: &str,
) -> (Vec<crate::api::AttachedVideoPayload>, String) {
    if payloads.is_empty() {
        return (Vec::new(), markdown.to_string());
    }
    let mut remapped = payloads.to_vec();
    let mut used_existing = vec![false; item.videos.len()];
    let mut used_ids: HashSet<String> = item.videos.iter().map(|video| video.id.clone()).collect();
    let mut next_number = used_ids
        .iter()
        .filter_map(|id| id.strip_prefix('v').and_then(|rest| rest.parse::<usize>().ok()))
        .max()
        .unwrap_or(0)
        + 1;
    let mut id_mapping: HashMap<String, String> = HashMap::new();
    for (index, payload) in remapped.iter_mut().enumerate() {
        let original_id = payload.normalized_id(index);
        let matched = item
            .videos
            .iter()
            .enumerate()
            .find(|(old_index, existing)| {
                !used_existing[*old_index] && video_identity_matches(payload, existing)
            })
            .map(|(old_index, _)| old_index);
        let assigned = if let Some(old_index) = matched {
            used_existing[old_index] = true;
            item.videos[old_index].id.clone()
        } else if used_ids.contains(&original_id) {
            let mut candidate = format!("v{next_number}");
            while used_ids.contains(&candidate) {
                next_number += 1;
                candidate = format!("v{next_number}");
            }
            next_number += 1;
            used_ids.insert(candidate.clone());
            candidate
        } else {
            used_ids.insert(original_id.clone());
            original_id.clone()
        };
        id_mapping.entry(original_id).or_insert_with(|| assigned.clone());
        payload.id = Some(assigned);
    }
    let markdown = article::rewrite_video_ids(markdown, &id_mapping);
    (remapped, markdown)
}

/// 强制重抓时把已有视频状态并进本次载荷：
/// 保留下载文件 / 本地封面 / 时长，迁移旧单槽 `files/original.mp4`，
/// 并原样保留本次载荷漏掉的已下载视频。
fn carry_over_existing_videos(dir: &Path, item: &ItemJson, prepared: &mut Vec<crate::api::ItemVideo>) {
    let legacy_file = item.video_file.clone().or_else(|| {
        let legacy = dir.join("files").join("original.mp4");
        legacy.is_file().then(|| "files/original.mp4".to_string())
    });
    let legacy_poster = (item.kind == ItemKind::Video)
        .then(|| item.cover.clone())
        .flatten();
    for (index, video) in prepared.iter_mut().enumerate() {
        if let Some(existing) = item.videos.iter().find(|existing| existing.id == video.id) {
            if video.file.is_none() {
                video.file = existing.file.clone();
            }
            if video.bytes == 0 {
                video.bytes = existing.bytes;
            }
            if video.duration_ms == 0 {
                video.duration_ms = existing.duration_ms;
            }
            if video.width == 0 {
                video.width = existing.width;
            }
            if video.height == 0 {
                video.height = existing.height;
            }
            if video.poster.is_none() {
                video.poster = existing.poster.clone();
            }
            continue;
        }
        // 旧单槽条目（没有 videos 数组）：仅当稳定来源身份可确认时才把兼容槽资源迁给首条视频。
        if index == 0 && item.videos.is_empty() && legacy_video_identity_matches(item, video) {
            if video.file.is_none() {
                video.file = legacy_file.clone();
            }
            if video.poster.is_none() {
                video.poster = legacy_poster.clone();
            }
            if video.duration_ms == 0 {
                video.duration_ms = item.duration_ms;
            }
        }
    }
    for existing in &item.videos {
        if !prepared.iter().any(|video| video.id == existing.id) {
            prepared.push(existing.clone());
        }
    }
}

fn ensure_article_images_complete(article: &CaptureArticle, report: &CaptureReport) -> Result<()> {
    if article.require_all_images && !report.failed.is_empty() {
        return Err(CoreError::Unsupported("文章配图未保存完整，请重试".to_string()));
    }
    Ok(())
}

/// 校验暂存目录里的整套文章资源：正文一致、元数据引用的文件全部存在且非空。
fn verify_staged_article(dir: &Path, item: &ItemJson, rewritten: &str) -> Result<()> {
    let content = fs::read_to_string(dir.join("files").join("content.md"))?;
    if content.as_bytes() != rewritten.as_bytes() {
        return Err(CoreError::Corrupt("重抓暂存正文校验失败".to_string()));
    }
    let mut refs: Vec<String> = Vec::new();
    if let Some(path) = item.cover.as_deref() {
        refs.push(path.to_string());
    }
    refs.extend(item.inline_images.iter().map(|image| image.path.clone()));
    refs.extend(item.videos.iter().flat_map(|video| {
        [video.poster.clone(), video.file.clone()]
            .into_iter()
            .flatten()
    }));
    refs.extend(item.site_icon.clone());
    refs.extend(item.author_avatar.clone());
    refs.extend(item.render.clone());
    refs.extend(item.live_photo_video.clone());
    refs.extend(capture::quote_avatar_paths(rewritten));
    for rel in refs {
        let rel_path = Path::new(&rel);
        let safe = !rel.trim().is_empty()
            && !rel_path.is_absolute()
            && rel_path
                .components()
                .all(|component| matches!(component, std::path::Component::Normal(_)));
        if !safe || !dir.join(rel_path).is_file() {
            return Err(CoreError::Corrupt(format!("重抓暂存资源缺失：{rel}")));
        }
    }
    Ok(())
}

/// 文章无配图封面时，把第 1 个视频的封面复制一份到 `files/cover.<ext>` 供列表卡片。
fn poster_as_cover(dir: &Path, poster: &VideoPoster) -> Result<(String, u32, u32, Vec<String>)> {
    let ext = poster
        .relative
        .rsplit_once('.')
        .map(|(_, ext)| ext)
        .filter(|ext| !ext.is_empty())
        .unwrap_or("jpg");
    let source = dir.join(&poster.relative);
    let bytes = fs::read(&source)?;
    // 派生文件名绑定当前封面字节：不同封面不会复用旧文件，尺寸/配色永远对应当前图像。
    let digest = hex_lower(&Sha256::digest(&bytes));
    let relative = format!("files/cover-{}.{ext}", &digest[..12]);
    let target = dir.join(&relative);
    atomic_write(&target, &bytes)?;
    Ok((relative, poster.width, poster.height, poster.palette.clone()))
}

/// 重复剪藏（非强制重抓）时只补视频元数据；不联网、不重抓封面。
fn attach_video_metadata(
    dir: &Path,
    item: &mut ItemJson,
    payloads: &[crate::api::AttachedVideoPayload],
) -> Result<()> {
    if payloads.is_empty() {
        return Ok(());
    }
    let fallback_source = item.source_url.clone().unwrap_or_default();
    let clean_attached_page = |payload: &crate::api::AttachedVideoPayload| {
        let raw = {
            let page = payload.page_url.trim();
            if page.is_empty() { fallback_source.as_str() } else { page }
        };
        let cleaned = crate::article::clean_source_url(raw);
        if cleaned.is_empty() { raw.to_string() } else { cleaned }
    };
    let mut first_clean = payloads[0].clone();
    first_clean.page_url = clean_attached_page(&payloads[0]);
    crate::util::atomic_write_json(&dir.join("video.json"), &first_clean)?;
    let first = &payloads[0];
    if item
        .platform
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .is_none()
    {
        item.platform = Some(
            first
                .platform
                .clone()
                .filter(|value| !value.trim().is_empty())
                .or_else(|| crate::video::detect_platform(&first_clean.page_url))
                .unwrap_or_else(|| "generic".to_string()),
        );
    }
    if item.media_url.is_none() {
        item.media_url = first.media_url.clone();
    }
    if item.duration_ms == 0
        && let Some(duration) = first.duration_ms
    {
        item.duration_ms = duration;
    }
    if item.expected_bytes.is_none() && first.expected_bytes.is_some() {
        item.expected_bytes = first.expected_bytes;
    }
    if item.videos.is_empty() {
        item.videos = payloads
            .iter()
            .enumerate()
            .map(|(index, payload)| crate::api::ItemVideo {
                id: payload.normalized_id(index),
                source_key: payload
                    .source_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|key| !key.is_empty())
                    .map(ToOwned::to_owned),
                page_url: clean_attached_page(payload),
                media_url: payload.media_url.clone(),
                platform: payload
                    .platform
                    .clone()
                    .unwrap_or_else(|| "generic".to_string()),
                poster: None,
                file: None,
                duration_ms: payload.duration_ms.unwrap_or(0),
                width: payload.width.unwrap_or(0),
                height: payload.height.unwrap_or(0),
                bytes: 0,
                content_sha256: None,
                content_bytes: None,
                expected_bytes: payload.expected_bytes,
                is_gif: payload.is_gif,
            })
            .collect();
    }
    Ok(())
}

/// 封面图是否被正文 Markdown（主地址或任一降级候选）实际引用。
fn cover_referenced_in_markdown(markdown: &str, image: &crate::api::CaptureImage) -> bool {
    markdown_references_image(markdown, &image.url)
        || image
            .fallback_urls
            .iter()
            .any(|fallback| markdown_references_image(markdown, fallback))
}

/// 正文是否以真正的 Markdown 图片语法引用了该 URL（原样或规范化后全等）。
///
/// 必须走 `pulldown_cmark` 解析：`<video poster="…">` 这类 HTML 属性里的同名字符串
/// 不是正文图片，用全文 `contains` 会把它误判成引用而残留 `files/inline/` 冗余图。
fn markdown_references_image(markdown: &str, url: &str) -> bool {
    let url = url.trim();
    if url.is_empty() {
        return false;
    }
    let normalized = article::normalize_url(Some(url));
    article::image_destinations(markdown).iter().any(|dest| {
        let dest = dest.trim();
        dest == url
            || (!normalized.is_empty()
                && (dest == normalized || article::normalize_url(Some(dest)) == normalized))
    })
}

/// 视频封面 URL 集合：同时收录原样与规范化形式，避免协议/末尾斜杠差异漏配。
fn video_poster_urls(videos: &[crate::api::AttachedVideoPayload]) -> HashSet<String> {
    videos
        .iter()
        .filter_map(|video| video.poster.as_deref())
        .flat_map(|poster| {
            let poster = poster.trim().to_string();
            let normalized = article::normalize_url(Some(&poster));
            [poster, normalized]
        })
        .filter(|url| !url.is_empty())
        .collect()
}

/// 命中视频封面 URL 时返回 `(原样, 规范化)` 两个键，供 `poster_bytes` 双键索引。
fn matched_poster_keys(poster_urls: &HashSet<String>, url: &str) -> Option<(String, String)> {
    let raw = url.trim();
    if raw.is_empty() {
        return None;
    }
    let normalized = article::normalize_url(Some(raw));
    if poster_urls.contains(raw) || (!normalized.is_empty() && poster_urls.contains(&normalized)) {
        Some((raw.to_string(), normalized))
    } else {
        None
    }
}

/// 把一条增量批注操作合并进当前高亮列表：按 ID 匹配，保持按正文起点排序。
fn apply_highlight_op(
    highlights: &mut Vec<crate::api::Highlight>,
    op: &crate::api::HighlightOp,
) {
    use crate::api::HighlightOp;
    match op {
        HighlightOp::Add(hl) | HighlightOp::Update(hl) => {
            if let Some(slot) = highlights.iter_mut().find(|existing| existing.id == hl.id) {
                *slot = hl.clone();
            } else {
                highlights.push(hl.clone());
            }
            highlights.sort_by_key(|h| h.start);
        }
        HighlightOp::Delete(id) => {
            highlights.retain(|h| &h.id != id);
        }
    }
}

fn valid_folder_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(CoreError::Unsupported("文件夹名不能为空".to_string()));
    }
    if name.chars().count() > 128 {
        return Err(CoreError::Unsupported("文件夹名过长".to_string()));
    }
    Ok(name.to_string())
}

fn apply_patch(item: &mut ItemJson, patch: &Patch, library: &LibraryJson) -> Result<()> {
    if let Some(title) = &patch.title {
        item.title = title.trim().to_string();
    }
    if let Some(note) = &patch.note {
        item.note = note.clone();
    }
    if let Some(tags) = &patch.tags {
        item.tags = normalize_tags(tags);
    } else if !patch.add_tags.is_empty() || !patch.remove_tags.is_empty() {
        let remove: std::collections::BTreeSet<String> =
            normalize_tags(&patch.remove_tags).into_iter().collect();
        let mut tags: Vec<String> = normalize_tags(&item.tags)
            .into_iter()
            .filter(|tag| !remove.contains(tag))
            .collect();
        tags.extend(normalize_tags(&patch.add_tags));
        item.tags = normalize_tags(tags);
    }
    if let Some(folders) = &patch.folders {
        let mut next = Vec::new();
        for folder in folders {
            if library.folder(folder).is_none() {
                return Err(CoreError::NotFound(format!("文件夹 {folder}")));
            }
            if !next.contains(folder) {
                next.push(folder.clone());
            }
        }
        item.folders = next;
    } else if !patch.add_folders.is_empty() || !patch.remove_folders.is_empty() {
        let mut next: Vec<FolderId> = item
            .folders
            .iter()
            .filter(|f| !patch.remove_folders.contains(*f))
            .cloned()
            .collect();
        for folder in &patch.add_folders {
            if library.folder(folder).is_none() {
                return Err(CoreError::NotFound(format!("文件夹 {folder}")));
            }
            if !next.contains(folder) {
                next.push(folder.clone());
            }
        }
        item.folders = next;
    }
    // 入夹即整理：收件箱条目被放进文件夹时自动转为「已整理」，
    // 显式 status 优先；归档条目不受影响，绝不因此取消归档。
    let moved_into_folder = patch
        .folders
        .as_ref()
        .is_some_and(|folders| !folders.is_empty())
        || !patch.add_folders.is_empty();
    if moved_into_folder && patch.status.is_none() && item.status == ItemStatus::Inbox {
        item.status = ItemStatus::Filed;
    }
    if let Some(favorite) = patch.favorite {
        item.favorite = favorite;
    }
    if let Some(status) = patch.status {
        item.status = status;
    }
    if let Some(path) = &patch.source_path {
        let trimmed = path.trim();
        item.source_path = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    if let Some(url) = &patch.source_url {
        let trimmed = url.trim();
        item.source_url = if trimmed.is_empty() {
            None
        } else {
            let cleaned = crate::article::scrub_share_token_url(trimmed);
            Some(if cleaned.is_empty() { trimmed.to_string() } else { cleaned })
        };
        item.source_open_url = crate::article::resolve_source_open_url(
            item.source_open_url.as_deref(),
            item.source_url.as_deref().unwrap_or(""),
        );
    }
    if let Some(read) = patch.read {
        item.read = read;
    }
    if let Some(rating) = patch.rating {
        if rating > 5 {
            return Err(CoreError::Unsupported(
                "评分必须在 0 到 5 之间".to_string(),
            ));
        }
        item.rating = rating;
    }
    if let Some(progress) = patch.read_progress {
        item.read_progress = progress.clamp(0.0, 1.0);
    }
    if let Some(highlights) = &patch.highlights {
        item.highlights = highlights.clone();
    }
    // 增量批注写：在写入锁内基于最新 item.json 逐条合并，绝不拿调用方旧列表整组覆盖。
    for op in &patch.highlight_ops {
        apply_highlight_op(&mut item.highlights, op);
    }
    // 先按现有真相源校验两类媒体标注，任一失败都不改写条目。
    let next_image_notes = patch
        .image_notes
        .as_ref()
        .map(|notes| {
            crate::media_notes::apply_image_notes_patch_restoring(
                &item.image_notes,
                notes,
                &patch.restored_image_note_ids,
            )
        })
        .transpose()?;
    let next_video_notes = patch
        .video_notes
        .as_ref()
        .map(|notes| {
            crate::media_notes::apply_video_notes_patch_restoring(
                &item.video_notes,
                notes,
                &patch.restored_video_note_ids,
            )
        })
        .transpose()?;
    if let Some(notes) = next_image_notes {
        item.image_notes = notes;
    }
    if let Some(notes) = next_video_notes {
        item.video_notes = notes;
    }
    if let Some(widths) = &patch.image_widths {
        item.image_widths = widths
            .iter()
            .map(|(dest, pct)| {
                (
                    dest.trim().to_string(),
                    crate::config::typography::clamp_image_width_pct_u8(*pct),
                )
            })
            .filter(|(dest, pct)| {
                !dest.is_empty() && *pct < crate::config::typography::IMAGE_WIDTH_PCT_MAX
            })
            .collect();
    }
    if patch.clear_failed_images {
        item.failed_images.clear();
        item.failed_images_dismissed = true;
    }
    Ok(())
}

/// 导出 Quiet 时使用的图片宽度比例与像素尺寸表：正文内联图 + 封面兜底。
fn quiet_image_export_meta(
    item: &crate::model::ItemJson,
) -> (
    std::collections::BTreeMap<String, u8>,
    std::collections::HashMap<String, (u32, u32)>,
) {
    let mut dims = std::collections::HashMap::new();
    for img in &item.inline_images {
        let key = img.path.trim();
        if !key.is_empty() {
            dims.entry(key.to_string()).or_insert((img.width, img.height));
        }
    }
    if let Some(cover) = item.cover.as_deref().map(str::trim).filter(|c| !c.is_empty())
        && item.width > 0
        && item.height > 0
    {
        dims.entry(cover.replace('\\', "/"))
            .or_insert((item.width, item.height));
    }
    let widths = item
        .image_widths
        .iter()
        .filter(|(dest, _)| !dest.trim().is_empty())
        .map(|(dest, pct)| (dest.trim().to_string(), *pct))
        .collect();
    (widths, dims)
}

pub(crate) fn format_ext(format: ImageFormat) -> Option<&'static str> {
    match format {
        ImageFormat::Jpeg => Some("jpg"),
        ImageFormat::Png => Some("png"),
        ImageFormat::Gif => Some("gif"),
        ImageFormat::WebP => Some("webp"),
        ImageFormat::Bmp => Some("bmp"),
        ImageFormat::Tiff => Some("tiff"),
        ImageFormat::Ico => Some("ico"),
        _ => None,
    }
}

pub(crate) fn is_supported_ext(ext: &str) -> bool {
    matches!(
        ext.to_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico" | "svg"
    )
}

pub(crate) fn is_known_unsupported(ext: &str) -> bool {
    matches!(
        ext.to_lowercase().as_str(),
        "heic"
            | "heif"
            | "avif"
            | "raw"
            | "cr2"
            | "cr3"
            | "nef"
            | "arw"
            | "dng"
            | "orf"
            | "rw2"
            | "raf"
            | "sr2"
            | "pef"
    )
}

fn collect_dir(dir: &Path, work: &mut Vec<Work>, failed: &mut Vec<(String, String)>) {
    for entry in walkdir::WalkDir::new(dir).follow_links(false) {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                let path = error
                    .path()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| dir.display().to_string());
                let detail = error
                    .io_error()
                    .map(|io| io.to_string())
                    .unwrap_or_else(|| error.to_string());
                failed.push((path, format!("无法访问目录或文件：{detail}")));
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default()
            .to_lowercase();
        if is_supported_ext(&ext)
            || is_known_unsupported(&ext)
            || crate::quiet_gallery::is_video_ext(&ext)
        {
            work.push(Work::File(path.to_path_buf()));
        }
    }
}

pub(crate) fn title_from(filename: &str, fallback: &str) -> String {
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .unwrap_or(fallback);
    stem.to_string()
}

pub(crate) fn set_mtime(path: &Path, mtime_ms: i64) {
    let Ok(file) = fs::OpenOptions::new().write(true).open(path) else {
        return;
    };
    let Ok(millis) = u64::try_from(mtime_ms) else {
        return;
    };
    let modified = UNIX_EPOCH + Duration::from_millis(millis);
    let times = fs::FileTimes::new()
        .set_accessed(modified)
        .set_modified(modified);
    let _ = file.set_times(times);
}

/// 重复引文重锚：按原偏移升序，优先比对旧正文前后文语境，其次按距离原 `start` 最近且
/// 不与前序已占用区间重叠选取新偏移。
fn reanchor_highlights(old: &str, markdown: &str, highlights: &mut [crate::api::Highlight]) {
    let mut order: Vec<usize> = (0..highlights.len()).collect();
    order.sort_by_key(|&ix| (highlights[ix].start, highlights[ix].end, ix));
    let mut claimed: Vec<(usize, usize)> = Vec::new();
    for ix in order {
        let hl = &mut highlights[ix];
        let trimmed = hl.quote.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut matches: Vec<(usize, usize)> = markdown
            .match_indices(trimmed)
            .map(|(pos, _)| (pos, pos + trimmed.len()))
            .collect();
        if matches.is_empty() && trimmed != hl.quote {
            matches = markdown
                .match_indices(&hl.quote)
                .map(|(pos, _)| (pos, pos + hl.quote.len()))
                .collect();
        }
        if matches.is_empty() {
            continue;
        }
        let unclaimed: Vec<(usize, usize)> = matches
            .iter()
            .copied()
            .filter(|&(s, e)| !claimed.iter().any(|&(cs, ce)| s < ce && cs < e))
            .collect();
        let pool = if unclaimed.is_empty() {
            &matches
        } else {
            &unclaimed
        };
        let old_ctx = (hl.start <= hl.end
            && hl.end <= old.len()
            && old.is_char_boundary(hl.start)
            && old.is_char_boundary(hl.end))
        .then(|| (&old[..hl.start], &old[hl.end..]));
        if let Some(&(best_start, best_end)) = pool.iter().min_by_key(|&&(pos, end)| {
            let ctx_score = old_ctx
                .map(|(old_pre, old_post)| {
                    let pre = old_pre
                        .chars()
                        .rev()
                        .zip(markdown[..pos].chars().rev())
                        .take(24)
                        .take_while(|(a, b)| a == b)
                        .count();
                    let post = old_post
                        .chars()
                        .zip(markdown[end..].chars())
                        .take(24)
                        .take_while(|(a, b)| a == b)
                        .count();
                    pre + post
                })
                .unwrap_or(0);
            (std::cmp::Reverse(ctx_score), pos.abs_diff(hl.start), pos)
        }) {
            hl.start = best_start;
            hl.end = best_end;
            claimed.push((best_start, best_end));
        }
    }
}

/// 每个条目最多保留的待推批注数；只有 Quiet 长期不可用才可能触顶。
const QUIET_PENDING_MAX: usize = 500;
/// 每个条目最多保留的 Quiet 版本快照数。
const QUIET_VERSIONS_MAX: usize = 30;
/// 每个条目 Quiet 版本目录的总字节上限；超出时继续删最旧的。
const QUIET_VERSIONS_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// 版本目录只增可控：按文件名（时间戳前缀）保留最新的，超出条数或总字节上限的删掉。
fn prune_quiet_versions(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(String, u64, PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("md"))
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let size = entry.metadata().ok()?.len();
            Some((name, size, entry.path()))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    let mut total = 0u64;
    let mut kept = 0usize;
    for (ix, (_, size, path)) in files.into_iter().enumerate() {
        kept += 1;
        // 最新一份永远保留：单篇快照本身就超字节上限时也至少留下它，
        // 否则指针已推进却没有任何存档可读。
        let over = kept > QUIET_VERSIONS_MAX
            || total.saturating_add(size) > QUIET_VERSIONS_MAX_BYTES;
        if ix > 0 && over {
            let _ = fs::remove_file(&path);
        } else {
            total = total.saturating_add(size);
        }
    }
}

/// Quiet 版本快照文件名：毫秒时间戳零填充，字典序即时间序。
fn quiet_version_file_name(synced_at: i64, rev: &str) -> String {
    let short: String = rev
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(12)
        .collect();
    let stamp = synced_at.max(0);
    if short.is_empty() {
        format!("{stamp:013}-version.md")
    } else {
        format!("{stamp:013}-{short}.md")
    }
}

struct VersionMeta {
    rev: String,
    synced_at: i64,
    doc: String,
}

/// 只读版本文件首行的元信息注释；损坏或缺失时返回 None（列表仍有文件名兜底）。
fn read_version_header(path: &Path) -> Option<VersionMeta> {
    use std::io::BufRead;
    let file = fs::File::open(path).ok()?;
    let mut reader = std::io::BufReader::new(std::io::Read::take(file, 2048));
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let json = line
        .trim()
        .strip_prefix("<!-- fullfold-quiet-version ")?
        .strip_suffix(" -->")?;
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    Some(VersionMeta {
        rev: value
            .get("rev")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        synced_at: value
            .get("synced_at")
            .and_then(|v| v.as_i64())
            .unwrap_or(0),
        doc: value
            .get("doc")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
    })
}

fn version_meta_from_name(name: &str) -> VersionMeta {
    let stem = name.strip_suffix(".md").unwrap_or(name);
    let (stamp, rev) = stem.split_once('-').unwrap_or((stem, ""));
    VersionMeta {
        rev: if rev == "version" {
            String::new()
        } else {
            rev.to_string()
        },
        synced_at: stamp.parse::<i64>().unwrap_or(0),
        doc: String::new(),
    }
}

fn original_file(item_dir: &Path) -> Option<PathBuf> {    let mut first_file = None;
    for entry in fs::read_dir(item_dir.join("files")).ok()?.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let stem = path.file_stem().and_then(|stem| stem.to_str());
        if stem.is_some_and(|stem| stem == "original") {
            return Some(path);
        }
        if !stem.is_some_and(|stem| stem == "poster") {
            first_file.get_or_insert(path);
        }
    }
    first_file
}

fn push_capture_warning(warnings: &mut Vec<String>, warning: impl Into<String>) {
    let warning = warning.into();
    if !warning.trim().is_empty() && !warnings.iter().any(|item| item == &warning) {
        warnings.push(warning);
    }
}

/// 文章来源为空或落在站点首页/列表页时的明确警告；不把列表页写进来源。
fn article_source_warning(source_url: &str) -> Option<String> {
    let trimmed = source_url.trim();
    if trimmed.is_empty() {
        return Some("未找到该文章对应的规范内容页，来源已留空".to_string());
    }
    if is_listing_or_home_source_url(trimmed) {
        return Some("当前页面是站点首页或列表页，未找到该文章对应的规范内容页，来源已留空".to_string());
    }
    None
}

/// 重复保存备注合并：旧备注为空则写入；已有不同内容则追加，不丢新备注、重复保存幂等。
fn merge_note_text(existing: &mut String, incoming: &str) -> bool {
    let note = incoming.trim();
    if note.is_empty() {
        return false;
    }
    let current = existing.trim();
    if current.is_empty() {
        *existing = note.to_string();
        return true;
    }
    if current == note {
        return false;
    }
    let current_segments: Vec<&str> = current
        .split("\n\n")
        .map(str::trim)
        .filter(|seg| !seg.is_empty())
        .collect();
    let incoming_segments: Vec<&str> = note
        .split("\n\n")
        .map(str::trim)
        .filter(|seg| !seg.is_empty())
        .collect();
    if !incoming_segments.is_empty()
        && current_segments
            .windows(incoming_segments.len())
            .any(|window| window == incoming_segments.as_slice())
    {
        return false;
    }
    *existing = format!("{current}\n\n{note}");
    true
}

fn resolve_article_source_url(
    raw: &str,
    chat_source_url: Option<&str>,
) -> (Option<String>, Option<String>) {
    if let Some(canonical) = chat_source_url {
        return (clean_option(Some(canonical)), None);
    }
    if let Some(warning) = article_source_warning(raw) {
        return (None, Some(warning));
    }
    let cleaned = crate::article::clean_source_url(raw);
    if cleaned.is_empty() {
        return (
            None,
            Some("未找到该文章对应的规范内容页，来源已留空".to_string()),
        );
    }
    (Some(cleaned), None)
}

fn is_unsplash_work_path(path: &str) -> bool {
    let trimmed = path.trim_start_matches('/');
    let first = trimmed.split('/').next().unwrap_or("");
    if ["premium_photo-", "premium_photos-", "premium_vector-", "premium_vectors-"]
        .iter()
        .any(|prefix| first.starts_with(prefix))
    {
        return true;
    }
    let segments: Vec<&str> = trimmed.split('/').filter(|seg| !seg.is_empty()).collect();
    let mut start = 0usize;
    if let Some(locale) = segments.first()
        && locale.len() >= 2
        && locale.len() <= 5
        && locale.chars().all(|ch| ch.is_ascii_alphabetic() || ch == '-')
        && !matches!(
            locale.to_ascii_lowercase().as_str(),
            "photos" | "collections" | "topics" | "search"
        )
    {
        start = 1;
    }
    let root = segments.get(start).copied().unwrap_or("");
    let has_work = segments.get(start + 1).is_some_and(|seg| !seg.is_empty());
    has_work
        && matches!(
            root.to_ascii_lowercase().as_str(),
            "photos" | "premium_photo" | "premium_photos" | "premium_vector" | "premium_vectors"
        )
}

fn is_pinterest_pin_path(path: &str) -> bool {
    let rest = path.trim_start_matches('/');
    rest.strip_prefix("pin/")
        .and_then(|tail| tail.chars().next())
        .is_some_and(|ch| ch.is_ascii_digit())
}

/// 站点首页/搜索/作者/列表/图板页：不能作为图片条目的来源。
fn is_listing_or_home_source_url(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw) else {
        return false;
    };
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    if matches!(
        host.as_str(),
        "x.com" | "www.x.com" | "mobile.x.com" | "twitter.com" | "www.twitter.com" | "mobile.twitter.com"
    ) {
        return crate::article::canonical_x_detail_url(raw).is_none();
    }
    if host == "unsplash.com" || host.ends_with(".unsplash.com") {
        return !is_unsplash_work_path(url.path());
    }
    if host.split('.').any(|label| label == "pinterest") {
        return !is_pinterest_pin_path(url.path());
    }
    false
}

/// 单图原页解析：返回 `(可落库来源, 留空原因)`。
///
/// - 单图级来源指向站点首页/列表页时忽略并留空；
/// - 为空时仅回退到可确认的作品页/普通文章页（已知图片站列表页与 X 列表页一律拒绝）；
/// - 任何来源都先剥离 utm 等追踪参数，X 详情规范为 `x.com/<handle>/status/<id>`。
fn resolve_image_source_url(
    image: &CaptureImage,
    source: &crate::api::CaptureSource,
) -> (Option<String>, Option<String>) {
    let from_image = clean_option(image.source_url.as_deref());
    let (raw, is_per_image) = match from_image {
        Some(value) => (value, true),
        None => match clean_option(Some(source.url.as_str())) {
            Some(value) => (value, false),
            None => {
                return (
                    None,
                    Some("未找到该图片对应的作品页链接，来源已留空".to_string()),
                );
            }
        },
    };
    if is_listing_or_home_source_url(&raw) {
        let reason = if is_per_image {
            "该图片的来源指向站点首页或列表页，已忽略并留空"
        } else {
            "当前页面是站点首页或列表页，未找到该图片对应的作品页，来源已留空"
        };
        return (None, Some(reason.to_string()));
    }
    let cleaned = crate::article::clean_source_url(&raw);
    if cleaned.is_empty() {
        return (
            None,
            Some("未找到该图片对应的作品页链接，来源已留空".to_string()),
        );
    }
    (Some(cleaned), None)
}

/// 单图级原页优先（旧测试/调用兼容；校验与警告走 `resolve_image_source_url`）。
fn effective_image_source_url(
    image: &CaptureImage,
    source: &crate::api::CaptureSource,
) -> Option<String> {
    resolve_image_source_url(image, source).0
}

/// 单图级作者优先；为空时回退来源作者。
/// 来源页是图片站/X 的列表/首页时，页面级作者可能是板主或列表页主体，绝不回退。
fn effective_image_author(
    image: &CaptureImage,
    source: &crate::api::CaptureSource,
) -> Option<String> {
    clean_option(image.author.as_deref()).or_else(|| {
        if is_listing_or_home_source_url(source.url.trim()) {
            None
        } else {
            clean_option(source.author.as_deref())
        }
    })
}

fn clean_option(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn is_byline_caption(value: &str) -> bool {
    let normalized = value.trim().to_ascii_lowercase().replace('：', ":");
    if normalized.is_empty() {
        return false;
    }
    normalized.starts_with("摄影师:")
        || normalized.starts_with("作者:")
        || normalized.starts_with("摄影:")
        || normalized.starts_with("photographer:")
        || normalized.starts_with("author:")
        || normalized.starts_with("photo by ")
        || normalized.starts_with("by @")
}

fn clear_title_candidate(value: &str, author: Option<&str>) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || is_byline_caption(trimmed) {
        return None;
    }
    if let Some(author) = author.map(str::trim).filter(|item| !item.is_empty())
        && trimmed.eq_ignore_ascii_case(author)
    {
        return None;
    }
    Some(trimmed.to_string())
}

/// 图片标题：清晰 alt → 作品/页面标题 → 非图注描述 → 文件名主干；绝不把「摄影师：X」「作者：X」当标题。
fn choose_image_title(
    image: &CaptureImage,
    source: &crate::api::CaptureSource,
    filename: &str,
) -> String {
    let author = effective_image_author(image, source);
    let listing = is_listing_or_home_source_url(source.url.trim());
    let mut candidates: Vec<&str> = Vec::new();
    candidates.push(image.alt.as_str());
    if !listing {
        candidates.push(source.title.as_str());
    }
    candidates.push(image.caption.as_str());
    for candidate in candidates {
        if let Some(clear) = clear_title_candidate(candidate, author.as_deref()) {
            return clear;
        }
    }
    if !listing {
        if let Some(clear) = clear_title_candidate(source.title.as_str(), author.as_deref()) {
            return clear;
        }
    }
    Path::new(filename)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .unwrap_or("未命名")
        .to_string()
}

fn normalized_image_ext(ext: &str) -> String {
    let lower = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    match lower.as_str() {
        "jpeg" | "jpe" | "jfif" => "jpg".to_string(),
        other => other.to_string(),
    }
}

fn is_known_image_ext(ext: &str) -> bool {
    matches!(
        normalized_image_ext(ext).as_str(),
        "jpg" | "png" | "webp" | "gif" | "avif" | "heic" | "heif" | "bmp" | "tif" | "tiff" | "svg" | "ico"
    )
}

/// 原始文件名：按实际格式补/纠正扩展名；`640` 这类纯数字或缺失 CDN 名用 `image-<sha8>.<ext>`。
fn choose_image_filename(url: &str, actual_ext: &str, sha256: &str) -> String {
    let actual = normalized_image_ext(actual_ext);
    let actual = if actual.is_empty() { "png".to_string() } else { actual };
    let raw = url_filename(url).unwrap_or_default();
    let trimmed = raw.trim();
    let (stem, raw_ext) = match trimmed.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && is_known_image_ext(ext) => (stem, Some(ext)),
        _ => (trimmed, None),
    };
    let stem = stem.trim_matches('.');
    let unusable_stem = stem.is_empty()
        || stem.chars().all(|ch| ch.is_ascii_digit())
        || matches!(stem.to_ascii_lowercase().as_str(), "original" | "image" | "img" | "file");
    if !unusable_stem {
        // 扩展名以实际解码格式为准；原始扩展名只是命名参考。
        let _ = raw_ext;
        return format!("{stem}.{actual}");
    }
    let sha8 = sha256.get(..8).filter(|part| part.len() == 8).unwrap_or(sha256);
    format!("image-{sha8}.{actual}")
}

fn url_filename(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    parsed
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .last()
        .map(ToOwned::to_owned)
}

/// 重复图片元数据合并：标签/文件夹取并集、备注追加不丢新内容；
/// 来源/作者/发布日期/摘要/EXIF 只从空值或明显不完整处补齐，现有更完整或有效值不覆盖。
fn merge_duplicate_image_fields(
    item: &mut ItemJson,
    image: &CaptureImage,
    source: &crate::api::CaptureSource,
    resolved_source_url: Option<&str>,
    tags: &[String],
    folders: &[FolderId],
    note: &str,
) -> bool {
    let mut changed = false;
    for tag in tags {
        if !item.tags.contains(tag) {
            item.tags.push(tag.clone());
            changed = true;
        }
    }
    for folder in folders {
        if !item.folders.contains(folder) {
            item.folders.push(folder.clone());
            changed = true;
        }
    }
    if merge_note_text(&mut item.note, note) {
        changed = true;
    }
    if item.status == ItemStatus::Inbox && !item.folders.is_empty() {
        item.status = ItemStatus::Filed;
        changed = true;
    }
    if let Some(candidate) = clean_option(resolved_source_url) {
        let current = item.source_url.as_deref().map(str::trim).unwrap_or("");
        let current_cleaned = crate::article::clean_source_url(current);
        let current_invalid = !current.is_empty() && is_listing_or_home_source_url(current);
        let current_dirty = !current.is_empty() && current_cleaned != current;
        let better = current.is_empty()
            || current_invalid
            || (current_dirty && current_cleaned == candidate);
        if better && current != candidate {
            item.source_url = Some(candidate);
            changed = true;
        }
    }
    if item.author.as_deref().map(str::trim).unwrap_or("").is_empty() {
        if let Some(author) = effective_image_author(image, source) {
            item.author = Some(author);
            changed = true;
        }
    }
    if let Some(published) = clean_option(image.published_at.as_deref())
        .or_else(|| clean_option(source.published_at.as_deref()))
        && merge_published_at(&mut item.published_at, published)
    {
        changed = true;
    }
    if item.excerpt.as_deref().map(str::trim).unwrap_or("").is_empty() {
        if let Some(excerpt) = clean_option(source.excerpt.as_deref()) {
            item.excerpt = Some(excerpt);
            changed = true;
        }
    }
    if let Some(incoming) = image.exif.as_ref() {
        let converted = crate::model::ItemExif::from_api(incoming);
        if !converted.is_empty() {
            let target = item.exif.get_or_insert_with(Default::default);
            changed |= fill_missing_exif(target, &converted);
        }
    }
    changed
}

fn merge_published_at(existing: &mut Option<String>, incoming: String) -> bool {
    let current = existing.as_deref().map(str::trim).unwrap_or("");
    let incoming = incoming.trim();
    if incoming.is_empty() || current == incoming {
        return false;
    }
    let better = current.is_empty()
        || (incoming.len() > current.len() && incoming.starts_with(current));
    if better {
        *existing = Some(incoming.to_string());
        true
    } else {
        false
    }
}

fn fill_missing_exif(
    target: &mut crate::model::ItemExif,
    incoming: &crate::model::ItemExif,
) -> bool {
    let mut changed = false;
    if target.camera.is_none() && incoming.camera.is_some() {
        target.camera = incoming.camera.clone();
        changed = true;
    }
    if target.lens.is_none() && incoming.lens.is_some() {
        target.lens = incoming.lens.clone();
        changed = true;
    }
    if target.taken_at.is_none() && incoming.taken_at.is_some() {
        target.taken_at = incoming.taken_at.clone();
        changed = true;
    }
    if target.iso.is_none() && incoming.iso.is_some() {
        target.iso = incoming.iso;
        changed = true;
    }
    if target.aperture.is_none() && incoming.aperture.is_some() {
        target.aperture = incoming.aperture.clone();
        changed = true;
    }
    if target.shutter.is_none() && incoming.shutter.is_some() {
        target.shutter = incoming.shutter.clone();
        changed = true;
    }
    if target.focal.is_none() && incoming.focal.is_some() {
        target.focal = incoming.focal.clone();
        changed = true;
    }
    changed
}

fn estimate_reading_min(text: &str) -> u32 {
    ((text.chars().count() as f64 / 500.0).ceil() as u32).max(1)
}

type DownloadResult = std::result::Result<capture::DownloadedImage, String>;

/// 未提交的重抓暂存目录守卫：任何提前返回都会清掉半成品，绝不留在条目目录里。
struct StageDirGuard {
    path: PathBuf,
}

impl Drop for StageDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// 计算文章配图的落盘路径：`(展示/正文引用路径, 需要另存的原件路径)`。
///
/// - 派生格式（SVG/TIFF/BMP/ICO/AVIF/HEIC 等带 `render` 预览的图片）：原件按封面/正文
///   分别保存，正文与封面引用派生 PNG 预览。
/// - 普通 PNG 无法从字节区分「独立原图」与「残留派生预览」。封面与正文统一复用已在用的
///   `files/inline/<sha8>.png` 内容校验命名，封面与正文指向同一文件，不重复保存字节，
///   旧库保持原样不迁移。
/// - 其他可直接显示的格式沿用 `files/cover.<ext>`。
fn captured_image_paths(
    is_cover: bool,
    downloaded: &capture::DownloadedImage,
) -> (String, Option<String>) {
    let sha8 = downloaded.sha256.get(..8).unwrap_or(&downloaded.sha256);
    if downloaded.render.is_some() {
        let original = if is_cover {
            format!("files/cover.{}", downloaded.ext)
        } else {
            format!("files/inline/{sha8}.{}", downloaded.ext)
        };
        let display = if is_cover {
            "files/cover.png".to_string()
        } else {
            format!("files/inline/{sha8}.png")
        };
        (display, Some(original))
    } else if is_cover && downloaded.ext != "png" {
        (format!("files/cover.{}", downloaded.ext), None)
    } else {
        (format!("files/inline/{sha8}.{}", downloaded.ext), None)
    }
}

/// 写入暂存区的媒体文件：已有同名文件且字节一致时直接复用（保留硬链接与共享原件）；
/// 内容寻址路径（`files/inline/<sha8>.*`）遇到异内容同名文件绝不覆盖，留给采纳校验判为不可用；
/// 固定封面路径（`files/cover.*`）才允许用本次抓取的新字节替换。
fn write_staged_media(path: &Path, relative: &str, bytes: &[u8]) -> Result<()> {
    if path.is_file() {
        if fs::read(path).is_ok_and(|existing| existing == bytes) {
            return Ok(());
        }
        if relative.starts_with("files/inline/") {
            return Ok(());
        }
    }
    atomic_write(path, bytes)
}

/// 强制重抓旧版固定命名 `files/cover.png` 的 PNG 文章时，若旧封面与新抓取字节
/// 完全一致，直接把旧文件改名到新的内容校验路径，不重复保存字节。
fn rename_legacy_png_cover(
    dir: &Path,
    legacy_cover: Option<&str>,
    target_rel: &str,
    downloaded: &capture::DownloadedImage,
) {
    if downloaded.render.is_some()
        || downloaded.ext != "png"
        || legacy_cover != Some("files/cover.png")
        || !target_rel.starts_with("files/inline/")
    {
        return;
    }
    let legacy = dir.join("files").join("cover.png");
    let target = dir.join(target_rel);
    if target.is_file() || !legacy.is_file() {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(&legacy) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return;
    }
    let Ok((_, sha256)) = crate::util::sha256_file(&legacy) else {
        return;
    };
    if sha256 != downloaded.sha256 {
        return;
    }
    if let Some(parent) = target.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::rename(&legacy, &target);
}

fn capture_image_key(index: usize, image: &CaptureImage) -> String {
    if image.data_base64.is_some() {
        format!("inline:{index}:{}", image.url)
    } else {
        format!("url:{}", image.url)
    }
}

/// 预测 AI 对话归档（含本地化图片路径）落库后的最终 Markdown 哈希，用于同范围去重。
///
/// 与 `capture_article_inner` 的图片落盘映射规则一致：内容寻址路径、透明占位图丢弃、
/// 内联 data 图限额与同字节复用均按真实逻辑预演；未解析或失败图片保留原 URL，使失败重存同样可判重复。
fn predicted_chat_markdown_sha(
    chat: &crate::chat::ChatArchive,
    payload: &CapturePayload,
    resolved: &HashMap<String, DownloadResult>,
    canonical_source_url: Option<&str>,
) -> String {
    let mut mapped = chat.clone();
    let mut mapping: HashMap<String, String> = HashMap::new();
    let mut dropped: HashSet<String> = HashSet::new();
    let mut saved_by_sha: HashMap<String, String> = HashMap::new();
    let base_url = payload.source.url.trim();
    let mut inline_data_count = 0usize;
    let mut cover_seen = false;
    for (idx, image) in payload.images.iter().enumerate() {
        let key = capture_image_key(idx, image);
        let Some(Ok(downloaded)) = resolved.get(&key) else {
            continue;
        };
        if downloaded.fully_transparent {
            add_capture_dropped_url(&mut dropped, base_url, &image.url);
            for fallback in &image.fallback_urls {
                let fallback = fallback.trim();
                if !fallback.is_empty() && fallback != image.url.trim() {
                    add_capture_dropped_url(&mut dropped, base_url, fallback);
                }
            }
            continue;
        }
        if image.url.trim().starts_with("data:") {
            let too_big = downloaded.bytes.len() > capture::MAX_INLINE_DATA_IMAGE_BYTES;
            let too_many = inline_data_count >= capture::MAX_INLINE_DATA_IMAGES;
            if too_big || too_many {
                continue;
            }
            inline_data_count += 1;
        }
        let is_cover = image.role.eq_ignore_ascii_case("cover") && !cover_seen;
        let relative = if let Some(existing) = saved_by_sha.get(&downloaded.sha256) {
            existing.clone()
        } else {
            let (relative, _) = captured_image_paths(is_cover, downloaded);
            saved_by_sha.insert(downloaded.sha256.clone(), relative.clone());
            relative
        };
        add_capture_mapping(&mut mapping, base_url, &image.url, &relative);
        for fallback in &image.fallback_urls {
            let fallback = fallback.trim();
            if !fallback.is_empty() && fallback != image.url.trim() {
                add_capture_mapping(&mut mapping, base_url, fallback, &relative);
            }
        }
        if is_cover {
            cover_seen = true;
        }
    }
    crate::chat::apply_image_mapping(&mut mapped, &mapping, &dropped);
    if let Some(canonical) = canonical_source_url {
        mapped.source_url = canonical.to_string();
    }
    let rendered = crate::chat::render_markdown(&mapped);
    hex_lower(&Sha256::digest(rendered.as_bytes()))
}

/// 续存时建立「提问图片 URL → 本地内容寻址路径」的可靠对应表。
///
/// 来源只有两类可靠证据：
/// 1. 本次已成功解析（非透明占位图）的图片，其内容寻址路径 `files/inline/<sha8>.<ext>`；
/// 2. 旧归档回答图片块里同一 URL 已记录的 `local_path`（历史已本地化事实）。
///
/// 本次解析成功的内容哈希优先于历史旧路径（同 URL 字节变化时可稳定对应到旧轮中内容相同的
/// 新本地图，重复保存不重复追加）；本次显式解析失败的 URL 不采信任何历史映射，避免把失败图
/// 冒认为旧本地图。仅当本次未携带该 URL 时才回退历史映射，且同一 URL 历史本地路径冲突时不建立映射。
fn question_image_aliases(
    base: &crate::chat::ChatArchive,
    resolved: &HashMap<String, DownloadResult>,
    images: &[CaptureImage],
) -> HashMap<String, String> {
    fn record(map: &mut HashMap<String, Option<String>>, url: &str, local: &str) {
        let url = url.trim();
        let local = local.trim();
        if url.is_empty() || local.is_empty() {
            return;
        }
        match map.get(url) {
            None => {
                map.insert(url.to_string(), Some(local.to_string()));
            }
            Some(Some(previous)) if previous != local => {
                map.insert(url.to_string(), None);
            }
            _ => {}
        }
    }
    let mut current: HashMap<String, Option<String>> = HashMap::new();
    let mut current_failed: HashSet<String> = HashSet::new();
    for (index, image) in images.iter().enumerate() {
        let url = image.url.trim();
        if url.is_empty() {
            continue;
        }
        let key = capture_image_key(index, image);
        match resolved.get(&key) {
            Some(Ok(downloaded)) if !downloaded.fully_transparent => {
                let (local, _original) = captured_image_paths(false, downloaded);
                record(&mut current, url, &local);
            }
            // 本次显式解析失败：该 URL 本次不可信，禁止回落到历史映射。
            Some(Err(_)) => {
                current_failed.insert(url.to_string());
            }
            _ => {}
        }
    }
    let mut historical: HashMap<String, Option<String>> = HashMap::new();
    for round in &base.rounds {
        for block in &round.answer {
            if block.kind == "image"
                && let (Some(url), Some(local)) = (block.url.as_deref(), block.local_path.as_deref())
            {
                record(&mut historical, url, local);
            }
        }
    }
    let mut aliases = HashMap::new();
    for (url, local) in historical {
        if current_failed.contains(&url) || current.contains_key(&url) {
            continue;
        }
        if let Some(local) = local {
            aliases.insert(url, local);
        }
    }
    for (url, local) in current {
        if current_failed.contains(&url) {
            continue;
        }
        if let Some(local) = local {
            aliases.insert(url, local);
        }
    }
    aliases
}

/// 记录本次已落盘图片的 URL 别名，供视频封面在同 URL 同内容时就地复用。
fn record_saved_image_url(
    saved: &mut HashMap<String, (String, u32, u32, String)>,
    base: &str,
    remote: &str,
    relative: &str,
    width: u32,
    height: u32,
    sha256: &str,
) {
    for key in [
        remote.to_string(),
        article::normalize_url(Some(remote)),
        article::resolve_url(base, remote),
    ] {
        if !key.is_empty() {
            saved.insert(
                key,
                (relative.to_string(), width, height, sha256.to_string()),
            );
        }
    }
}

fn lookup_saved_image_url(
    saved: &HashMap<String, (String, u32, u32, String)>,
    url: &str,
) -> Option<(String, u32, u32, String)> {
    saved
        .get(url)
        .or_else(|| saved.get(&article::normalize_url(Some(url))))
        .cloned()
}

fn add_capture_mapping(
    mapping: &mut HashMap<String, String>,
    base: &str,
    remote: &str,
    local: &str,
) {
    for key in [
        remote.to_string(),
        article::normalize_url(Some(remote)),
        article::resolve_url(base, remote),
    ] {
        if !key.is_empty() {
            mapping.insert(key, local.to_string());
        }
    }
}

/// 记录被拒图片的等价 URL 形式，供正文引用清理按同一口径全等匹配。
fn add_capture_dropped_url(dropped: &mut HashSet<String>, base: &str, remote: &str) {
    for key in [
        remote.to_string(),
        article::normalize_url(Some(remote)),
        article::resolve_url(base, remote),
    ] {
        if !key.is_empty() {
            dropped.insert(key);
        }
    }
}

fn source_image(item_dir: &Path) -> Option<PathBuf> {
    let item = read_item_json(item_dir).ok()?;
    if item.kind == ItemKind::Video {
        // 已下载的视频返回可播放原片；秒存条目与历史条目回退到封面帧。
        if let Some(relative) = &item.video_file {
            let path = item_dir.join(relative);
            if path.is_file() {
                return Some(path);
            }
        }
        let legacy = item_dir.join("files").join("original.mp4");
        if legacy.is_file() {
            return Some(legacy);
        }
        if let Some(cover) = &item.cover {
            let path = item_dir.join(cover);
            if path.is_file() {
                return Some(path);
            }
        }
        let poster = item_dir.join("files").join("poster.jpg");
        return poster.is_file().then_some(poster);
    }
    if item.kind == ItemKind::Article {
        if let Some(cover) = &item.cover {
            let path = item_dir.join(cover);
            if path.is_file() {
                return Some(path);
            }
        }
        let inline = item_dir.join("files").join("inline");
        let mut entries = fs::read_dir(inline).ok()?.flatten();
        return entries
            .find(|entry| entry.path().is_file())
            .map(|entry| entry.path());
    }
    original_file(item_dir)
}

/// 展示链路取图：有条目派生 PNG（`files/render.png` 等）时优先返回它，否则回退原图。
pub(crate) fn display_source(item_dir: &Path) -> Option<PathBuf> {
    if let Ok(item) = read_item_json(item_dir) {
        if let Some(relative) = &item.render {
            let path = item_dir.join(relative);
            if path.is_file() {
                return Some(path);
            }
        }
        if item.kind == ItemKind::Video {
            // 卡片与灯箱统一用封面帧显示；可播放原片只走 original_path / video_file。
            if let Some(cover) = &item.cover {
                let path = item_dir.join(cover);
                if path.is_file() {
                    return Some(path);
                }
            }
            let poster = item_dir.join("files").join("poster.jpg");
            return poster.is_file().then_some(poster);
        }
    }
    source_image(item_dir)
}

/// 后台主色回填取图：优先派生渲染图，其次原图 / 视频封面 / 文章封面；
/// 按候选顺序尝试解码，首个可解码文件的结果即主色来源。
fn item_palette_from_disk(dir: &Path, item: &ItemJson) -> Vec<String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(render) = item.render.as_deref() {
        candidates.push(dir.join(render));
    }
    match item.kind {
        ItemKind::Image => {
            if let Some(original) = original_file(dir) {
                candidates.push(original);
            }
            candidates.push(dir.join("files").join("render.png"));
        }
        ItemKind::Video => {
            if let Some(cover) = item.cover.as_deref() {
                candidates.push(dir.join(cover));
            }
            for ext in ["jpg", "jpeg", "png", "webp"] {
                candidates.push(dir.join("files").join(format!("poster.{ext}")));
            }
        }
        ItemKind::Article => {
            if let Some(cover) = item.cover.as_deref() {
                candidates.push(dir.join(cover));
            }
            for name in ["cover.png", "cover.jpg", "cover.jpeg", "cover.webp"] {
                candidates.push(dir.join("files").join(name));
            }
        }
    }
    candidates
        .into_iter()
        .find_map(|path| {
            if !path.is_file() {
                return None;
            }
            let bytes = fs::read(&path).ok()?;
            let decoded = image::load_from_memory(&bytes).ok()?;
            let orientation = meta::orientation_bytes(&bytes);
            let image = meta::apply_orientation(decoded, orientation);
            if image.width() == 0 || image.height() == 0 {
                return None;
            }
            Some(palette::extract(&image))
        })
        .unwrap_or_default()
}

fn reason(error: &CoreError) -> String {
    match error {
        CoreError::NotFound(message) => format!("找不到：{message}"),
        CoreError::Io(error) => format!("读写失败：{error}"),
        CoreError::Unsupported(message) => message.clone(),
        CoreError::Corrupt(message) => format!("数据损坏：{message}"),
        CoreError::Locked(message) => format!("被占用：{message}"),
        CoreError::Canceled => "已取消".to_string(),
    }
}


#[cfg(test)]
mod trash_move_tests {
    use super::*;

    #[test]
    fn metadata_write_failure_after_trash_move_restores_the_directory() {
        let root = tempfile::tempdir().unwrap();
        let backend = Fullfold::open(root.path()).unwrap();
        let capture = backend.save_video_clipping(&crate::video::VideoClippingRequest {
            page_url: "https://example.com/video".into(),
            ..Default::default()
        }).unwrap();
        let source = backend.locate(&capture.id).unwrap().dir;
        let trash = backend.meta_path().join("trash").join(&capture.id);
        for (from, to, trashed) in [(&source, &trash, false), (&trash, &source, true)] {
            let before = fs::read(from.join("item.json")).unwrap();
            let mut item = read_item_json(from).unwrap();
            set_deleted_at(&mut item, (!trashed).then(now_ms));
            {
                let _guard = backend.write_guard().unwrap();
                let result = backend.move_trash_item_locked(from, to, &item, |destination, _| {
                    assert_eq!(destination, to);
                    assert!(destination.is_dir());
                    Err(CoreError::Io(std::io::Error::other("模拟条目写入失败")))
                });
                assert!(result.is_err());
            }
            assert!(!to.exists());
            assert_eq!(fs::read(from.join("item.json")).unwrap(), before);
            assert_eq!(backend.counts().unwrap().trashed, usize::from(trashed));
            assert!(!backend.db().unwrap().is_dirty().unwrap());
            if trashed {
                backend.restore(&[capture.id.clone()]).unwrap();
            } else {
                backend.trash(&[capture.id.clone()]).unwrap();
            }
        }
    }
}

#[cfg(test)]
mod capture_metadata_tests {
    use super::*;
    use crate::api::CaptureSource;

    fn image(author: Option<&str>, source_url: Option<&str>) -> CaptureImage {
        CaptureImage {
            url: "https://example.com/a.jpg".into(),
            author: author.map(str::to_string),
            source_url: source_url.map(str::to_string),
            live_video_url: None,
            live_video_data_base64: None,
            ..Default::default()
        }
    }

    fn source(author: Option<&str>, url: &str) -> CaptureSource {
        CaptureSource {
            url: url.into(),
            title: "t".into(),
            site: "s".into(),
            author: author.map(str::to_string),
            published_at: None,
            excerpt: None,
            private_url: None,
        }
    }

    #[test]
    fn per_image_author_and_source_url_win_over_page_source() {
        let img = image(Some("  Jane Doe "), Some(" https://unsplash.com/photos/1 "));
        let src = source(Some("Page Author"), "https://unsplash.com/s/photos/x");
        assert_eq!(effective_image_author(&img, &src).as_deref(), Some("Jane Doe"));
        assert_eq!(
            effective_image_source_url(&img, &src).as_deref(),
            Some("https://unsplash.com/photos/1")
        );
    }

    #[test]
    fn missing_per_image_metadata_falls_back_to_page_source() {
        let img = image(None, Some("   "));
        let src = source(Some("Page Author"), "https://www.bilibili.com/video/BV1");
        assert_eq!(effective_image_author(&img, &src).as_deref(), Some("Page Author"));
        assert_eq!(
            effective_image_source_url(&img, &src).as_deref(),
            Some("https://www.bilibili.com/video/BV1")
        );
    }
}

#[cfg(test)]
mod sync_conflict_index_tests {
    use super::*;
    use crate::api::{
        CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource,
    };
    use crate::recapture::RecaptureChoice;
    use crate::sync::LocalDirStorage;
    use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    fn png_bytes(seed: u8) -> Vec<u8> {
        let mut image = RgbaImage::new(8, 8);
        for (x, y, pixel) in image.enumerate_pixels_mut() {
            *pixel = Rgba([
                seed.wrapping_add(x as u8 * 5),
                seed.wrapping_add(y as u8 * 7),
                150,
                255,
            ]);
        }
        let mut buffer = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut buffer, ImageFormat::Png)
            .unwrap();
        buffer.into_inner()
    }

    fn base64_encode(bytes: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
            let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
            let triple = (b0 << 16) | (b1 << 8) | b2;
            out.push(TABLE[((triple >> 18) & 63) as usize] as char);
            out.push(TABLE[((triple >> 12) & 63) as usize] as char);
            out.push(if chunk.len() > 1 {
                TABLE[((triple >> 6) & 63) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                TABLE[(triple & 63) as usize] as char
            } else {
                '='
            });
        }
        out
    }

    fn data_url(bytes: &[u8]) -> String {
        format!("data:image/png;base64,{}", base64_encode(bytes))
    }

    fn article_payload(
        slug: &str,
        markdown: &str,
        seed: u8,
        title: &str,
    ) -> CapturePayload {
        let inline_png = png_bytes(seed);
        let cover_png = png_bytes(seed.wrapping_add(1));
        let html = format!("<!doctype html><html><body><p>{markdown}</p></body></html>");
        CapturePayload {
            kind: CaptureKind::Article,
            source: CaptureSource {
                url: format!("https://example.test/{slug}"),
                title: title.to_string(),
                site: "example.test".to_string(),
                ..Default::default()
            },
            images: vec![
                CaptureImage {
                    url: "https://example.test/inline.png".to_string(),
                    alt: "正文图".to_string(),
                    role: "inline".to_string(),
                    data_base64: Some(data_url(&inline_png)),
                    ..Default::default()
                },
                CaptureImage {
                    url: "https://example.test/cover.png".to_string(),
                    alt: "封面".to_string(),
                    role: "cover".to_string(),
                    data_base64: Some(data_url(&cover_png)),
                    ..Default::default()
                },
            ],
            article: Some(CaptureArticle {
                markdown: markdown.to_string(),
                html,
                text: markdown.to_string(),
                reading_min: 1,
                template: None,
                chat: None,
                ..Default::default()
            }),
            tags: vec!["conflict-index".to_string()],
            note: "conflict-index".to_string(),
            ..Default::default()
        }
    }

    fn import_png(library: &Fullfold, name: &str, bytes: Vec<u8>) -> String {
        library
            .import(
                vec![ImportSource::Bytes {
                    bytes,
                    filename: name.to_string(),
                }],
                &mut |_| {},
            )
            .unwrap()
            .imported_ids[0]
            .clone()
    }

    fn push_all(library: &Fullfold, remote: &LocalDirStorage) {
        for _ in 0..8 {
            if !library.sync_push(remote).unwrap().has_more_pending {
                return;
            }
        }
        panic!("测试批次未在预期次数内推完");
    }

    fn item_dir_of(library: &Fullfold, id: &str) -> PathBuf {
        let file = library.original_path(&id.to_string()).unwrap();
        let mut dir = file.parent().unwrap().to_path_buf();
        while !dir.join("item.json").is_file() {
            dir = dir
                .parent()
                .expect("条目目录应包含 item.json")
                .to_path_buf();
        }
        dir
    }

    fn assert_probe_bounded(conflicts: &[CloudSyncConflict], total_items: usize) {
        let distinct_items: std::collections::BTreeSet<&str> =
            conflicts.iter().map(|item| item.item_id.as_str()).collect();
        let attachment_conflicts = conflicts
            .iter()
            .filter(|item| item.kind == CloudSyncConflictKind::Attachment)
            .count();
        let (item_reads, attachment_checks) = super::sync_conflict_read_probe();
        assert_eq!(
            item_reads,
            distinct_items.len(),
            "只应读取存在冲突候选的条目，不遍历无关条目：{conflicts:?}"
        );
        assert_eq!(
            attachment_checks, attachment_conflicts,
            "只应检查索引登记的冲突附件路径"
        );
        assert!(item_reads < total_items, "候选读取不得覆盖无关条目");
    }

    fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect_files(&path, out);
            } else {
                out.push(path);
            }
        }
    }

    #[test]
    fn indexed_conflicts_cover_real_flows_scope_rebuild_and_reopen() {
        let root = tempfile::tempdir().unwrap();
        let lib_a = root.path().join("lib_a");
        let lib_b = root.path().join("lib_b");
        let remote = LocalDirStorage::new(root.path().join("remote"));

        // 未启用普通图库：不创建同步状态、不读取任何条目。
        let plain = Fullfold::open_with_sync_install_id(
            root.path().join("plain"),
            "install-conflict-plain",
        )
        .unwrap();
        import_png(&plain, "plain.png", png_bytes(1));
        super::reset_sync_conflict_read_probe();
        assert!(plain.cloud_sync_conflicts().unwrap().is_empty());
        assert_eq!(super::sync_conflict_read_probe(), (0, 0));
        assert!(!root
            .path()
            .join("plain/.fullfold/sync/state.db")
            .exists());

        let a = Fullfold::open_with_sync_install_id(&lib_a, "install-conflict-a").unwrap();
        let b = Fullfold::open_with_sync_install_id(&lib_b, "install-conflict-b").unwrap();
        a.sync_enable().unwrap();
        let decoys: Vec<String> = (0..18)
            .map(|index| import_png(&a, &format!("decoy-{index}.png"), png_bytes(index + 1)))
            .collect();
        let title_id = decoys[0].clone();
        push_all(&a, &remote);
        b.sync_join(&remote).unwrap();
        b.sync_pull(&remote).unwrap();
        let total_items = decoys.len() + 2;

        // 无冲突：索引为空时不读取任何条目/附件。
        super::reset_sync_conflict_read_probe();
        assert!(b.cloud_sync_conflicts().unwrap().is_empty());
        assert_eq!(super::sync_conflict_read_probe(), (0, 0));

        // 标题冲突：只读候选条目并可按原稿解决。
        a.patch(
            &title_id,
            &Patch {
                title: Some("A 标题".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        b.patch(
            &title_id,
            &Patch {
                title: Some("B 标题".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        push_all(&a, &remote);
        b.sync_pull(&remote).unwrap();
        super::reset_sync_conflict_read_probe();
        let conflicts = b.cloud_sync_conflicts().unwrap();
        let title_conflict = conflicts
            .iter()
            .find(|conflict| {
                conflict.kind == CloudSyncConflictKind::Title && conflict.item_id == title_id
            })
            .expect("应发现标题冲突");
        assert!(title_conflict.original_titles.iter().any(|t| t == "A 标题"));
        assert!(title_conflict.original_titles.iter().any(|t| t == "B 标题"));
        assert_probe_bounded(&conflicts, total_items);
        let rejected = b
            .cloud_sync_resolve_title(&title_id, "不是原稿")
            .unwrap_err()
            .to_string();
        assert!(rejected.contains("原稿"), "{rejected}");
        let chosen = title_conflict.original_titles[0].clone();
        let resolved = b.cloud_sync_resolve_title(&title_id, &chosen).unwrap();
        assert_eq!(resolved.title, chosen);
        super::reset_sync_conflict_read_probe();
        assert!(b.cloud_sync_conflicts().unwrap().is_empty());
        assert_eq!(super::sync_conflict_read_probe(), (0, 0));
        push_all(&b, &remote);
        a.sync_pull(&remote).unwrap();
        assert_eq!(a.item(&title_id).unwrap().title, chosen);

        // 纯正文冲突：真实双库离线重抓不同正文（配图相同），只产生正文冲突副本。
        let body_initial = article_payload("body-conflict", "# 纯正文\n\n初始。", 30, "纯正文");
        let body_id = a
            .save_capture(&body_initial, &mut |_| {})
            .unwrap()
            .items[0]
            .clone();
        push_all(&a, &remote);
        b.sync_pull(&remote).unwrap();
        let body_a =
            article_payload("body-conflict", "# 纯正文\n\n离线甲稿。", 30, "纯正文");
        let body_b =
            article_payload("body-conflict", "# 纯正文\n\n离线乙稿。", 30, "纯正文");
        a.apply_article_recapture(&body_id, &body_a, RecaptureChoice::Overwrite, &mut |_| {})
            .unwrap();
        b.apply_article_recapture(&body_id, &body_b, RecaptureChoice::Overwrite, &mut |_| {})
            .unwrap();
        push_all(&a, &remote);
        b.sync_pull(&remote).unwrap();
        super::reset_sync_conflict_read_probe();
        let conflicts = b.cloud_sync_conflicts().unwrap();
        let body_conflicts: Vec<_> = conflicts
            .iter()
            .filter(|conflict| conflict.item_id == body_id)
            .collect();
        assert!(!body_conflicts.is_empty());
        assert!(body_conflicts
            .iter()
            .all(|conflict| conflict.kind == CloudSyncConflictKind::Attachment));
        let body_conflict = body_conflicts
            .iter()
            .find(|conflict| {
                conflict
                    .relative_path
                    .as_deref()
                    .is_some_and(|path| path.ends_with("content.md"))
            })
            .expect("应发现正文冲突副本");
        let body_dir = item_dir_of(&b, &body_id);
        let conflict_path = body_conflict.file_path.as_deref().unwrap();
        assert!(conflict_path.starts_with(&body_dir));
        let conflict_bytes = fs::read(conflict_path).unwrap();
        assert_eq!(body_conflict.bytes, conflict_bytes.len() as u64);
        let main_text =
            fs::read_to_string(b.article(&body_id).unwrap().markdown_path).unwrap();
        let conflict_text = String::from_utf8(conflict_bytes).unwrap();
        let combined = format!("{main_text}\n{conflict_text}");
        assert!(combined.contains("离线甲稿。") && combined.contains("离线乙稿。"));
        assert_probe_bounded(&conflicts, total_items);
        push_all(&b, &remote);
        a.sync_pull(&remote).unwrap();
        super::reset_sync_conflict_read_probe();
        let after_body_push = b.cloud_sync_conflicts().unwrap();
        assert!(after_body_push
            .iter()
            .any(|conflict| conflict.id == body_conflict.id));
        assert_probe_bounded(&after_body_push, total_items);

        // 附件冲突：真实双库离线重抓不同图片，冲突副本字节来自真实附件且原件保留。
        let image_initial = article_payload("image-conflict", "# 附件冲突\n\n初始。", 40, "附件冲突");
        let image_id = a
            .save_capture(&image_initial, &mut |_| {})
            .unwrap()
            .items[0]
            .clone();
        push_all(&a, &remote);
        b.sync_pull(&remote).unwrap();
        let image_a = article_payload("image-conflict", "# 附件冲突\n\nA 稿。", 41, "附件冲突");
        let image_b = article_payload("image-conflict", "# 附件冲突\n\nB 稿。", 42, "附件冲突");
        a.apply_article_recapture(&image_id, &image_a, RecaptureChoice::Overwrite, &mut |_| {})
            .unwrap();
        b.apply_article_recapture(&image_id, &image_b, RecaptureChoice::Overwrite, &mut |_| {})
            .unwrap();
        push_all(&a, &remote);
        b.sync_pull(&remote).unwrap();
        super::reset_sync_conflict_read_probe();
        let conflicts = b.cloud_sync_conflicts().unwrap();
        let image_conflicts: Vec<_> = conflicts
            .iter()
            .filter(|conflict| {
                conflict.item_id == image_id
                    && conflict.kind == CloudSyncConflictKind::Attachment
            })
            .collect();
        assert!(
            !image_conflicts.is_empty(),
            "应发现真实附件冲突副本：{conflicts:#?}"
        );
        let image_dir = item_dir_of(&b, &image_id);
        let expected_pngs: Vec<Vec<u8>> = (40u8..=43).map(png_bytes).collect();
        let mut retained_text = fs::read_to_string(
            b.article(&image_id).unwrap().markdown_path,
        )
        .unwrap();
        for conflict in &image_conflicts {
            let relative = conflict.relative_path.as_deref().unwrap();
            assert!(relative.contains("conflict-"), "{relative}");
            let path = conflict.file_path.as_deref().unwrap();
            assert!(path.starts_with(&image_dir));
            let bytes = fs::read(path).unwrap();
            assert_eq!(conflict.bytes, bytes.len() as u64);
            if let Ok(text) = String::from_utf8(bytes.clone()) {
                retained_text.push_str(&text);
            }
        }
        assert!(retained_text.contains("A 稿。") && retained_text.contains("B 稿。"));
        let mut all_files = Vec::new();
        collect_files(&image_dir, &mut all_files);
        let file_bytes: Vec<Vec<u8>> = all_files
            .iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "png"))
            .filter_map(|path| fs::read(path).ok())
            .collect();
        for seed in [41u8, 42u8] {
            assert!(
                file_bytes.iter().any(|bytes| bytes == &png_bytes(seed)),
                "冲突双方的图片字节都应保留（seed={seed}）"
            );
        }
        assert!(
            expected_pngs
                .iter()
                .any(|expected| file_bytes.iter().any(|bytes| bytes == expected)),
            "真实重抓的 PNG 附件应至少保留一份"
        );
        assert_probe_bounded(&conflicts, total_items);

        // 显式重建路径：旧/缺失冲突索引按基线/待发重建，再重开仍只读索引。
        let before_drop = conflicts;
        {
            let state_db = lib_b.join(".fullfold/sync/state.db");
            let conn = rusqlite::Connection::open(&state_db).unwrap();
            conn.busy_timeout(Duration::from_secs(5)).unwrap();
            conn.execute("DROP TABLE conflict_index", []).unwrap();
            conn.execute(
                "DELETE FROM meta WHERE key = 'conflict_index_version'",
                [],
            )
            .unwrap();
        }
        super::reset_sync_conflict_read_probe();
        let rebuilt = b.cloud_sync_conflicts().unwrap();
        assert_eq!(rebuilt, before_drop, "旧状态库应按基线/待发重建冲突索引");
        assert_probe_bounded(&rebuilt, total_items);

        drop(b);
        let reopened =
            Fullfold::open_with_sync_install_id(&lib_b, "install-conflict-b").unwrap();
        super::reset_sync_conflict_read_probe();
        let after_reopen = reopened.cloud_sync_conflicts().unwrap();
        assert_eq!(after_reopen, before_drop);
        assert_probe_bounded(&after_reopen, total_items);

        // 返回路径受条目目录限制：冲突副本换成指向外部的符号链接后不得返回。
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let target = after_reopen
                .iter()
                .find(|conflict| conflict.kind == CloudSyncConflictKind::Attachment)
                .expect("应有附件冲突副本");
            let path = target.file_path.as_deref().unwrap();
            let external = root.path().join("external-secret.png");
            fs::write(&external, b"external-secret").unwrap();
            fs::remove_file(path).unwrap();
            symlink(&external, path).unwrap();
            let filtered = reopened.cloud_sync_conflicts().unwrap();
            assert!(
                !filtered.iter().any(|conflict| conflict.id == target.id),
                "符号链接冲突副本不得返回"
            );
            for conflict in &filtered {
                if let Some(file_path) = &conflict.file_path {
                    assert!(file_path.starts_with(&lib_b), "{}", file_path.display());
                    assert!(
                        !fs::symlink_metadata(file_path)
                            .unwrap()
                            .file_type()
                            .is_symlink(),
                        "不得返回符号链接路径"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod cloud_sync_storage_accounting_tests {
    use super::*;
    use crate::api::{CloudSyncProvider, CloudSyncTarget};
    use crate::sync::{BoundedObject, SyncStorage};
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    struct LoopbackHttp {
        addr: SocketAddr,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
        partial_calls: Arc<AtomicUsize>,
    }

    impl LoopbackHttp {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let addr = listener.local_addr().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_thread = stop.clone();
            let partial_calls = Arc::new(AtomicUsize::new(0));
            let partial_thread = partial_calls.clone();
            let handle = thread::spawn(move || {
                while !stop_thread.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                            if let Some(target) = Self::read_target(&mut stream) {
                                let _ = Self::write_response(&mut stream, &target, &partial_thread);
                            }
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                addr,
                stop,
                handle: Some(handle),
                partial_calls,
            }
        }

        fn read_target(stream: &mut TcpStream) -> Option<String> {
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 2048];
            loop {
                let read = stream.read(&mut chunk).ok()?;
                if read == 0 {
                    return None;
                }
                buffer.extend_from_slice(&chunk[..read]);
                if let Some(position) = buffer.windows(4).position(|part| part == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buffer[..position]);
                    let line = head.lines().next()?;
                    return line.split_whitespace().nth(1).map(str::to_string);
                }
                if buffer.len() > 32 * 1024 {
                    return None;
                }
            }
        }

        fn write_response(
            stream: &mut TcpStream,
            target: &str,
            partial_calls: &AtomicUsize,
        ) -> std::io::Result<()> {
            let diagnostic = b"missing diagnostic body";
            let full = b"0123456789";
            if target.contains("missing") {
                let head = format!(
                    "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    diagnostic.len()
                );
                stream.write_all(head.as_bytes())?;
                stream.write_all(diagnostic)?;
            } else if target.contains("auth") {
                let body = b"unauthorized-auth-body";
                let head = format!(
                    "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(head.as_bytes())?;
                stream.write_all(body)?;
            } else if target.contains("partial") {
                let attempt = partial_calls.fetch_add(1, Ordering::SeqCst);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    full.len()
                );
                stream.write_all(head.as_bytes())?;
                stream.write_all(if attempt == 0 { &full[..4] } else { full })?;
            } else {
                let head = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                stream.write_all(head.as_bytes())?;
            }
            stream.flush()
        }

        fn endpoint(&self) -> String {
            format!("http://{}", self.addr)
        }

        fn partial_calls(&self) -> usize {
            self.partial_calls.load(Ordering::SeqCst)
        }
    }

    impl Drop for LoopbackHttp {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = TcpStream::connect(self.addr);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn target(provider: CloudSyncProvider, endpoint: String) -> CloudSyncTarget {
        CloudSyncTarget {
            provider,
            endpoint,
            bucket: "example-bucket".to_string(),
            region: "auto".to_string(),
            prefix: "fullfold".to_string(),
            path_style: Some(true),
            username: "example-access".to_string(),
            secret: "example-secret".to_string(),
            session_token: None,
        }
    }

    #[test]
    fn production_wrapper_chain_reports_real_bounded_receipts() {
        let diagnostic_len = b"missing diagnostic body".len() as u64;
        let full = b"0123456789".to_vec();
        for provider in [CloudSyncProvider::WebDav, CloudSyncProvider::S3] {
            let server = LoopbackHttp::start();
            let endpoint = match provider {
                CloudSyncProvider::WebDav => format!("{}/dav/", server.endpoint()),
                CloudSyncProvider::S3 => server.endpoint(),
            };
            let cloud = build_cloud_sync_storage(&target(provider, endpoint)).unwrap();
            let cancel = AtomicBool::new(false);
            let guarded = CanceledStorage {
                inner: &cloud,
                cancel: &cancel,
            };
            let missing = guarded
                .get_bounded_accounted("attachments/missing", 128)
                .unwrap();
            assert_eq!(missing.object, BoundedObject::Missing);
            assert_eq!(
                missing.bytes_read, diagnostic_len,
                "production wrapper must forward 404 diagnostic bytes ({provider:?})"
            );
            let partial = guarded
                .get_bounded_accounted("attachments/partial", 14)
                .unwrap();
            assert_eq!(partial.object, BoundedObject::Found(full.clone()));
            assert_eq!(
                partial.bytes_read, 14,
                "production wrapper must forward 4 lost + 10 final bytes ({provider:?})"
            );
            assert_eq!(server.partial_calls(), 2);

            let auth = guarded.get_bounded_with_usage("attachments/auth", 5);
            let error = auth
                .outcome
                .expect_err("401 must be classified as authentication failure");
            assert!(error.cloud_sync_auth_failed(), "{error}");
            assert_eq!(
                auth.bytes_read, 5,
                "error receipt must retain consumed diagnostic bytes ({provider:?})"
            );
            let _ = endpoint;
        }
    }
}
