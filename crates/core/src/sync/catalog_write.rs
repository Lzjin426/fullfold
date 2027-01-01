//! 写端轻量目录：首次/重建全量生成，后续批次只增量重写受影响页与提交清单。

use crate::api::{Backend, CloudSyncCatalogProgress, CoreError, ItemKind, Result};
use crate::model::{ItemJson, read_item_json};
use crate::sync::catalog::{
    CATALOG_MANIFEST_KEY, CATALOG_PAGE_SIZE, CATALOG_PAGES_PREFIX, CATALOG_PREVIEWS_PREFIX,
    CATALOG_VERSION, CatalogBlobRef, CatalogEntry, CatalogManifest, CatalogMember, CatalogPage,
    CatalogPageMeta, CatalogRebuildReport, media_ref, member_key, parse_manifest, parse_page,
    sha256_hex,
};
use crate::sync::hooks::recover_dirty;
use crate::sync::install::open_existing_store;
use crate::sync::protocol::{
    ChangeBody, DeviceProgress, SYNC_PROTOCOL, SyncChange, validate_device_id,
    validate_device_progress, validate_item_id,
};
use crate::sync::state::{SyncStore, collect_attachments};
use crate::sync::storage::{ConditionalPut, SyncStorage};
use crate::util::{new_id, normalize_tags, rfc3339_to_ms};
use std::collections::{BTreeMap, BTreeSet};

const MAX_CATALOG_COMMIT_ATTEMPTS: usize = 16;
const DEVICES_PREFIX: &str = "devices/";
const PROGRESS_FILE: &str = "progress.json";

enum CommitResult {
    Written,
    Conflict,
}

struct BatchCatalogSnapshot {
    library_id: String,
    changes: BTreeMap<String, (String, bool)>,
    purged: BTreeSet<String>,
    built: BTreeMap<String, BuiltEntry>,
}

/// 会影响目录预览/正文/媒体引用的字段；仅标题/标签/笔记等变更复用既有预览引用。
const CONTENT_FIELDS: &[&str] = &[
    "inline_images",
    "cover",
    "cover_derived",
    "image_widths",
    "site_icon",
    "author_avatar",
    "bytes",
    "sha256",
    "reading_min",
    "excerpt",
    "template",
    "chat",
    "duration_ms",
    "platform",
    "media_url",
    "expected_bytes",
    "videos",
    "is_live_photo",
];

#[derive(Debug, Clone)]
struct BuiltEntry {
    entry: CatalogEntry,
    preview: Option<(String, Vec<u8>)>,
}

#[derive(Debug)]
struct PageSlot {
    meta: CatalogPageMeta,
    page: Option<CatalogPage>,
    dirty: bool,
    new_page: bool,
}

impl PageSlot {
    fn new(page_id: String) -> Self {
        Self {
            meta: CatalogPageMeta {
                key: String::new(),
                page_id,
                sha256: String::new(),
                bytes: 0,
                count: 0,
                live_count: 0,
                newest_ms: 0,
                oldest_ms: 0,
            },
            page: None,
            dirty: false,
            new_page: true,
        }
    }
}

fn sort_entries(entries: &mut [CatalogEntry]) {
    entries.sort_by(|a, b| {
        b.added_at_ms
            .cmp(&a.added_at_ms)
            .then_with(|| b.id.cmp(&a.id))
    });
}

fn refresh_meta_from_entries(slot: &mut PageSlot) {
    let Some(page) = slot.page.as_ref() else {
        return;
    };
    slot.meta.count = page.entries.len();
    slot.meta.live_count = page.entries.iter().filter(|entry| !entry.deleted).count();
    slot.meta.newest_ms = page
        .entries
        .first()
        .map(|entry| entry.added_at_ms)
        .unwrap_or(0);
    slot.meta.oldest_ms = page
        .entries
        .last()
        .map(|entry| entry.added_at_ms)
        .unwrap_or(0);
}

fn load_slot(
    slots: &mut [PageSlot],
    index: usize,
    storage: &dyn SyncStorage,
    library_id: &str,
) -> Result<()> {
    if slots[index].page.is_some() {
        return Ok(());
    }
    let meta = slots[index].meta.clone();
    if slots[index].new_page {
        slots[index].page = Some(CatalogPage {
            protocol: SYNC_PROTOCOL,
            library_id: library_id.to_string(),
            catalog_version: CATALOG_VERSION,
            page_id: meta.page_id,
            entries: Vec::new(),
        });
        return Ok(());
    }
    let bytes = storage
        .get(&meta.key)?
        .ok_or_else(|| CoreError::Corrupt(format!("远端缺少轻量目录页：{}", meta.key)))?;
    let page = parse_page(&bytes, &meta, library_id)?;
    slots[index].page = Some(page);
    Ok(())
}

fn page_entries<'a>(
    slots: &'a mut [PageSlot],
    index: usize,
    storage: &dyn SyncStorage,
    library_id: &str,
) -> Result<&'a mut Vec<CatalogEntry>> {
    load_slot(slots, index, storage, library_id)?;
    Ok(&mut slots[index].page.as_mut().expect("loaded page").entries)
}

fn find_member_page(
    storage: &dyn SyncStorage,
    manifest: &CatalogManifest,
    slots: &[PageSlot],
    item_id: &str,
) -> Result<Option<String>> {
    let Some(bytes) = storage.get(&member_key(item_id))? else {
        return Ok(None);
    };
    let Ok(member) = serde_json::from_slice::<CatalogMember>(&bytes) else {
        return Ok(None);
    };
    if member.protocol != SYNC_PROTOCOL
        || member.catalog_version != CATALOG_VERSION
        || member.library_id != manifest.library_id
        || member.epoch != manifest.epoch
    {
        return Ok(None);
    }
    if slots.iter().any(|slot| slot.meta.page_id == member.page_id) {
        Ok(Some(member.page_id))
    } else {
        Ok(None)
    }
}

fn locate_existing_entry(
    storage: &dyn SyncStorage,
    manifest: &CatalogManifest,
    slots: &mut Vec<PageSlot>,
    item_id: &str,
    added_at_ms: i64,
) -> Result<Option<(usize, usize, bool)>> {
    if let Some(page_id) = find_member_page(storage, manifest, slots, item_id)? {
        if let Some(index) = slots.iter().position(|slot| slot.meta.page_id == page_id) {
            let entries = page_entries(slots, index, storage, &manifest.library_id)?;
            if let Some(pos) = entries.iter().position(|entry| entry.id == item_id) {
                return Ok(Some((index, pos, true)));
            }
        }
        // 成员指针存在但目标页找不到条目：属于异常状态，才回退全页查找。
        for index in 0..slots.len() {
            let entries = page_entries(slots, index, storage, &manifest.library_id)?;
            if let Some(pos) = entries.iter().position(|entry| entry.id == item_id) {
                return Ok(Some((index, pos, false)));
            }
        }
        return Ok(None);
    }
    // 正常改名由成员指针定向定位；正常新增没有成员指针。仅在按时间排序可能落入的
    // 页范围（含边界时间相同的页）按需查找，避免为新增条目逐页扫描整份目录。
    for (index, meta) in manifest.pages.iter().enumerate() {
        if meta.newest_ms >= added_at_ms && meta.oldest_ms <= added_at_ms {
            let entries = page_entries(slots, index, storage, &manifest.library_id)?;
            if let Some(pos) = entries.iter().position(|entry| entry.id == item_id) {
                return Ok(Some((index, pos, false)));
            }
        }
    }
    Ok(None)
}

fn locate_entry_for_purge(
    storage: &dyn SyncStorage,
    manifest: &CatalogManifest,
    slots: &mut Vec<PageSlot>,
    item_id: &str,
) -> Result<Option<(usize, usize)>> {
    if let Some(page_id) = find_member_page(storage, manifest, slots, item_id)?
        && let Some(index) = slots.iter().position(|slot| slot.meta.page_id == page_id)
    {
        let entries = page_entries(slots, index, storage, &manifest.library_id)?;
        if let Some(pos) = entries.iter().position(|entry| entry.id == item_id) {
            return Ok(Some((index, pos)));
        }
    }
    // 成员指针缺失/过期（旧目录或已清空重试）才回退逐页查找。
    for index in 0..slots.len() {
        let entries = page_entries(slots, index, storage, &manifest.library_id)?;
        if let Some(pos) = entries.iter().position(|entry| entry.id == item_id) {
            return Ok(Some((index, pos)));
        }
    }
    Ok(None)
}

fn preview_source_for(item: &ItemJson) -> String {
    match item.kind {
        ItemKind::Image => format!(
            "image:{}:{}:{}",
            item.sha256,
            item.ext,
            item.render.as_deref().unwrap_or("")
        ),
        ItemKind::Article => {
            let inline: Vec<&str> = item
                .inline_images
                .iter()
                .map(|image| image.path.as_str())
                .collect();
            format!(
                "article:{}:{}:{}",
                item.cover.as_deref().unwrap_or(""),
                item.sha256,
                inline.join("|")
            )
        }
        ItemKind::Video => format!(
            "video:{}:{}",
            item.cover.as_deref().unwrap_or(""),
            item.sha256
        ),
    }
}

fn base_entry(item: &ItemJson, version: &str, deleted: bool) -> CatalogEntry {
    let status = match item.status {
        crate::api::ItemStatus::Inbox => "inbox",
        crate::api::ItemStatus::Filed => "filed",
        crate::api::ItemStatus::Archived => "archived",
    };
    let kind = match item.kind {
        ItemKind::Image => "image",
        ItemKind::Article => "article",
        ItemKind::Video => "video",
    };
    CatalogEntry {
        id: item.id.clone(),
        version: version.to_string(),
        added_at_ms: rfc3339_to_ms(&item.added_at).unwrap_or(0),
        kind: kind.to_string(),
        title: item.title.clone(),
        tags: normalize_tags(&item.tags),
        note: item.note.clone(),
        status: status.to_string(),
        deleted,
        preview: None,
        body: None,
        media: Vec::new(),
        preview_source: None,
    }
}

fn build_entry(
    item: &ItemJson,
    item_dir: &std::path::Path,
    version: &str,
    deleted: bool,
    existing: Option<&CatalogEntry>,
    rebuild_content: bool,
) -> Result<BuiltEntry> {
    let mut entry = base_entry(item, version, deleted);
    if !rebuild_content && let Some(previous) = existing {
        entry.preview = previous.preview.clone();
        entry.body = previous.body.clone();
        entry.media = previous.media.clone();
        entry.preview_source = previous.preview_source.clone();
        return Ok(BuiltEntry {
            entry,
            preview: None,
        });
    }
    let attachments = collect_attachments(item_dir)?;
    match item.kind {
        ItemKind::Image => {
            if !item.sha256.is_empty()
                && let Some(original) = attachments.iter().find(|att| att.sha256 == item.sha256)
            {
                entry.media.push(CatalogBlobRef {
                    key: format!("attachments/{}", original.sha256),
                    path: Some(original.path.clone()),
                    sha256: original.sha256.clone(),
                    bytes: original.bytes,
                });
            }
        }
        ItemKind::Article => {
            entry.body = media_ref(&attachments, "files/content.md");
            let mut wanted: Vec<String> = Vec::new();
            if let Some(cover) = item.cover.as_deref() {
                wanted.push(cover.to_string());
            }
            for image in &item.inline_images {
                wanted.push(image.path.clone());
            }
            for path in wanted {
                if let Some(blob) = media_ref(&attachments, &path)
                    && !entry.media.iter().any(|existing| existing.key == blob.key)
                {
                    entry.media.push(blob);
                }
            }
        }
        ItemKind::Video => {
            // 视频原件按需且暂不自动传输；目录只保留封面小预览与内容身份摘要。
        }
    }
    let source = preview_source_for(item);
    entry.preview_source = Some(source);
    if let Some(source_path) = crate::backend::display_source(item_dir)
        && let Ok((bytes, ext)) = crate::thumb::encode_catalog_preview(&source_path, 256)
        && !bytes.is_empty()
    {
        let sha256 = sha256_hex(&bytes);
        let key = format!("{CATALOG_PREVIEWS_PREFIX}{sha256}.{ext}");
        entry.preview = Some(CatalogBlobRef {
            key: key.clone(),
            path: None,
            sha256,
            bytes: bytes.len() as u64,
        });
        return Ok(BuiltEntry {
            entry,
            preview: Some((key, bytes)),
        });
    }
    Ok(BuiltEntry {
        entry,
        preview: None,
    })
}

fn build_entry_on_demand(
    ff: &crate::backend::Fullfold,
    item_id: &str,
    version: &str,
) -> Result<Option<BuiltEntry>> {
    let _guard = ff.write_guard()?;
    let library_id = ff.info().id;
    recover_dirty(ff)?;
    let store = open_existing_store(ff, &library_id)?;
    if store.unsynced_item_ids()?.contains(item_id) {
        // 目录发布等网络期间又出现本机草稿：保持远端旧条目，绝不上屏新稿。
        return Ok(None);
    }
    match ff.locate(item_id) {
        Ok(located) => {
            let item = read_item_json(&located.dir)?;
            let deleted = located.trashed || item.deleted_at.is_some();
            Ok(Some(build_entry(
                &item,
                &located.dir,
                version,
                deleted,
                None,
                true,
            )?))
        }
        Err(CoreError::NotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

fn change_affects_content(change: &SyncChange) -> bool {
    match &change.body {
        ChangeBody::Create { .. } => true,
        ChangeBody::Update {
            fields,
            attachments,
            ..
        } => {
            !attachments.is_empty()
                || fields
                    .extra
                    .keys()
                    .any(|key| CONTENT_FIELDS.contains(&key.as_str()))
        }
        ChangeBody::Library { .. } | ChangeBody::Purge { .. } => false,
    }
}

fn serialize_page(page: &CatalogPage) -> Result<Vec<u8>> {
    serde_json::to_vec(page)
        .map_err(|error| CoreError::Corrupt(format!("轻量目录页序列化失败：{error}")))
}

fn serialize_manifest(manifest: &CatalogManifest) -> Result<Vec<u8>> {
    serde_json::to_vec(manifest)
        .map_err(|error| CoreError::Corrupt(format!("轻量目录清单序列化失败：{error}")))
}

fn serialize_member(member: &CatalogMember) -> Result<Vec<u8>> {
    serde_json::to_vec(member)
        .map_err(|error| CoreError::Corrupt(format!("轻量目录成员序列化失败：{error}")))
}

struct CatalogWrites<'a> {
    notify: &'a mut dyn FnMut(CloudSyncCatalogProgress),
    progress: CloudSyncCatalogProgress,
}

impl<'a> CatalogWrites<'a> {
    fn new(notify: &'a mut dyn FnMut(CloudSyncCatalogProgress)) -> Self {
        Self {
            notify,
            progress: CloudSyncCatalogProgress { attempt: 0, written: 0, total: 0 },
        }
    }

    fn begin(&mut self, objects_before_manifest: usize) {
        self.progress.attempt += 1;
        self.progress.written = 0;
        self.progress.total = objects_before_manifest + 1;
        (self.notify)(self.progress);
    }

    fn written(&mut self) {
        self.progress.written += 1;
        (self.notify)(self.progress);
    }

    fn put(&mut self, storage: &dyn SyncStorage, key: &str, bytes: &[u8]) -> Result<()> {
        storage.put(key, bytes)?;
        self.written();
        Ok(())
    }
}

fn put_previews(
    storage: &dyn SyncStorage,
    previews: &BTreeMap<String, Vec<u8>>,
    writes: &mut CatalogWrites<'_>,
) -> Result<()> {
    for (key, bytes) in previews {
        writes.put(storage, key, bytes)?;
    }
    Ok(())
}

struct PreparedCatalog {
    library_id: String,
    epoch: String,
    previews: BTreeMap<String, Vec<u8>>,
    pages: Vec<(String, Vec<u8>)>,
    members: BTreeMap<String, String>,
    manifest_bytes: Vec<u8>,
    report: CatalogRebuildReport,
}

impl PreparedCatalog {
    fn write_objects(&self, storage: &dyn SyncStorage, writes: &mut CatalogWrites<'_>) -> Result<()> {
        writes.begin(self.previews.len() + self.pages.len() + self.members.len());
        put_previews(storage, &self.previews, writes)?;
        for (key, bytes) in &self.pages {
            writes.put(storage, key, bytes)?;
        }
        for (item_id, page_id) in &self.members {
            let member = CatalogMember {
                protocol: SYNC_PROTOCOL,
                library_id: self.library_id.clone(),
                catalog_version: CATALOG_VERSION,
                epoch: self.epoch.clone(),
                page_id: page_id.clone(),
            };
            writes.put(storage, &member_key(item_id), &serialize_member(&member)?)?;
        }
        Ok(())
    }
}

struct CatalogSnapshot {
    library_id: String,
    protocol: u32,
    device_id: String,
    cursors: BTreeMap<String, u64>,
    local_known_ids: BTreeSet<String>,
    unsynced: BTreeSet<String>,
    purged_ids: BTreeSet<String>,
    built: BTreeMap<String, BuiltEntry>,
}

fn capture_full_snapshot(ff: &crate::backend::Fullfold) -> Result<CatalogSnapshot> {
    let _guard = ff.write_guard()?;
    let library_id = ff.info().id;
    recover_dirty(ff)?;
    let store = open_existing_store(ff, &library_id)?;
    let status = store.status()?;
    let device_id = store.device_id().to_string();
    let protocol = store.protocol();
    let unsynced = store.unsynced_item_ids()?;
    let purged_ids = store.locally_purged_ids()?;
    let scanned = crate::index::scan(ff.root());
    if scanned.failed > 0 {
        return Err(CoreError::Corrupt(format!(
            "构建轻量目录前扫描发现 {} 个条目无法读取",
            scanned.failed
        )));
    }
    let local_known_ids: BTreeSet<String> = scanned
        .items
        .iter()
        .map(|entry| entry.item.id.clone())
        .collect();
    let mut built = BTreeMap::new();
    for scanned_item in &scanned.items {
        let item = &scanned_item.item;
        if unsynced.contains(&item.id) {
            continue;
        }
        let deleted = scanned_item.trashed || item.deleted_at.is_some();
        let version = format!("{device_id}-cat-{}", item.rev);
        let built_entry = build_entry(item, &scanned_item.dir, &version, deleted, None, true)?;
        built.insert(item.id.clone(), built_entry);
    }
    Ok(CatalogSnapshot {
        library_id,
        protocol,
        device_id,
        cursors: status.cursors,
        local_known_ids,
        unsynced,
        purged_ids,
        built,
    })
}

fn capture_batch_snapshot(
    ff: &crate::backend::Fullfold,
    batch: &crate::sync::RemoteBatch,
) -> Result<BatchCatalogSnapshot> {
    let _guard = ff.write_guard()?;
    let library_id = ff.info().id;
    recover_dirty(ff)?;
    let store = open_existing_store(ff, &library_id)?;
    let unsynced = store.unsynced_item_ids()?;
    let mut changes = BTreeMap::new();
    let mut purged = BTreeSet::new();
    for change in &batch.changes {
        match &change.body {
            ChangeBody::Library { .. } => continue,
            ChangeBody::Purge { item_ids, .. } => {
                // 清空是永久删除：目录需移除对应条目并重算所属页的 live/trashed 计数。
                // 同批后续若重建同 ID（协议常规不会复用 ID），再按后续条目变更处理。
                for item_id in item_ids {
                    validate_item_id(item_id)?;
                    changes.remove(item_id);
                    purged.insert(item_id.clone());
                }
            }
            ChangeBody::Create { .. } | ChangeBody::Update { .. } => {
                validate_item_id(&change.item_id)?;
                if unsynced.contains(&change.item_id) {
                    // 本地在该批次之后又编辑出了未提交草稿：目录先保持已提交旧值，绝不上屏新稿。
                    continue;
                }
                purged.remove(&change.item_id);
                let affects = change_affects_content(change);
                changes
                    .entry(change.item_id.clone())
                    .and_modify(|entry: &mut (String, bool)| {
                        entry.0 = change.change_id.clone();
                        entry.1 |= affects;
                    })
                    .or_insert((change.change_id.clone(), affects));
            }
        }
    }
    let mut built = BTreeMap::new();
    for (item_id, (version, affects_content)) in &changes {
        match ff.locate(item_id) {
            Ok(located) => {
                let item = read_item_json(&located.dir)?;
                let deleted = located.trashed || item.deleted_at.is_some();
                let built_entry = if *affects_content {
                    build_entry(&item, &located.dir, version, deleted, None, true)?
                } else {
                    // 仅元数据变化不读取原图/正文附件；内容引用在日志更新时复用远端旧值。
                    BuiltEntry {
                        entry: base_entry(&item, version, deleted),
                        preview: None,
                    }
                };
                built.insert(item_id.clone(), built_entry);
            }
            Err(CoreError::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(BatchCatalogSnapshot {
        library_id,
        changes,
        purged,
        built,
    })
}

fn ensure_remote_history_pulled(
    storage: &dyn SyncStorage,
    snapshot: &CatalogSnapshot,
) -> Result<()> {
    for key in storage.list(DEVICES_PREFIX)? {
        let rest = key
            .strip_prefix(DEVICES_PREFIX)
            .ok_or_else(|| CoreError::Corrupt(format!("远端设备键非法：{key}")))?;
        let (device, file) = rest
            .split_once('/')
            .ok_or_else(|| CoreError::Corrupt(format!("远端设备键结构非法：{key}")))?;
        if file != PROGRESS_FILE || device.contains('/') {
            return Err(CoreError::Corrupt(format!("远端设备键结构非法：{key}")));
        }
        validate_device_id(device)?;
        let bytes = storage
            .get(&key)?
            .ok_or_else(|| CoreError::Corrupt(format!("远端设备进度缺失：{key}")))?;
        let progress: DeviceProgress = serde_json::from_slice(&bytes)
            .map_err(|error| CoreError::Corrupt(format!("设备进度损坏：{error}")))?;
        validate_device_progress(
            &progress,
            device,
            &snapshot.library_id,
            snapshot.protocol,
        )?;
        if device == snapshot.device_id {
            continue;
        }
        let cursor = snapshot.cursors.get(device).copied().unwrap_or(0);
        if progress.latest_seq > cursor {
            return Err(CoreError::Unsupported(format!(
                "远端设备 {device} 还有 {} 个已提交批次本机尚未拉取，无法安全重建轻量目录；请先同步完整后再重建",
                progress.latest_seq - cursor
            )));
        }
    }
    Ok(())
}

fn load_catalog_entries(
    storage: &dyn SyncStorage,
    manifest: &CatalogManifest,
) -> Result<BTreeMap<String, CatalogEntry>> {
    let mut entries = BTreeMap::new();
    for meta in &manifest.pages {
        let bytes = storage
            .get(&meta.key)?
            .ok_or_else(|| CoreError::Corrupt(format!("远端缺少轻量目录页：{}", meta.key)))?;
        let page = parse_page(&bytes, meta, &manifest.library_id)?;
        for entry in page.entries {
            if entries.insert(entry.id.clone(), entry).is_some() {
                return Err(CoreError::Corrupt("远端轻量目录包含重复条目".to_string()));
            }
        }
    }
    Ok(entries)
}

fn entries_equivalent(local: &CatalogEntry, remote: &CatalogEntry) -> bool {
    local.id == remote.id
        && local.added_at_ms == remote.added_at_ms
        && local.kind == remote.kind
        && local.title == remote.title
        && local.tags == remote.tags
        && local.note == remote.note
        && local.status == remote.status
        && local.deleted == remote.deleted
        && local.body == remote.body
        && local.media == remote.media
        && local.preview_source == remote.preview_source
}

fn prepare_rebuild_from_snapshot(
    snapshot: &CatalogSnapshot,
    storage: &dyn SyncStorage,
    existing_manifest: Option<&CatalogManifest>,
    batch_versions: Option<&BTreeMap<String, String>>,
) -> Result<PreparedCatalog> {
    let mut previews = BTreeMap::new();
    let mut entries: Vec<CatalogEntry> = Vec::new();
    if let Some(remote_manifest) = existing_manifest {
        let remote_entries = load_catalog_entries(storage, remote_manifest)?;
        for (id, remote_entry) in &remote_entries {
            if let Some(local_entry) = snapshot.built.get(id) {
                if !entries_equivalent(&local_entry.entry, remote_entry) {
                    return Err(CoreError::Unsupported(format!(
                        "轻量目录重建发现条目 {id} 与远端已发布内容不一致（本机可能尚未同步完整），已拒绝重建；请先同步完整后再重试"
                    )));
                }
                continue;
            }
            if snapshot.purged_ids.contains(id) {
                // 旧版 purge-only 批次未更新目录时，远端页仍残留已清空条目；
                // 重建时按已拉取的清空历史移除，避免旧墓碑永久阻塞目录修复。
                continue;
            }
            if snapshot.local_known_ids.contains(id) && snapshot.unsynced.contains(id) {
                // 本机有未提交新稿：保留远端已提交旧条目，绝不把草稿写进目录。
                entries.push(remote_entry.clone());
                continue;
            }
            return Err(CoreError::Unsupported(format!(
                "远端轻量目录包含本机缺失的已提交条目 {id}，已拒绝重建以免丢失已发布内容；请先同步完整后再重试"
            )));
        }
    }
    for (id, built) in &snapshot.built {
        let mut entry = built.entry.clone();
        if let Some(version) = batch_versions.and_then(|versions| versions.get(id)) {
            entry.version = version.clone();
        }
        if let Some((key, bytes)) = &built.preview {
            previews.entry(key.clone()).or_insert_with(|| bytes.clone());
        }
        entries.push(entry);
    }
    sort_entries(&mut entries);
    let epoch = new_id("cat");
    let mut pages = Vec::new();
    let mut members = BTreeMap::new();
    for chunk in entries.chunks(CATALOG_PAGE_SIZE) {
        let page_id = new_id("pg");
        let page = CatalogPage {
            protocol: SYNC_PROTOCOL,
            library_id: snapshot.library_id.clone(),
            catalog_version: CATALOG_VERSION,
            page_id: page_id.clone(),
            entries: chunk.to_vec(),
        };
        let bytes = serialize_page(&page)?;
        let sha256 = sha256_hex(&bytes);
        let key = format!("{CATALOG_PAGES_PREFIX}{sha256}.json");
        let meta = CatalogPageMeta {
            key: key.clone(),
            page_id: page_id.clone(),
            sha256,
            bytes: bytes.len() as u64,
            count: chunk.len(),
            live_count: chunk.iter().filter(|entry| !entry.deleted).count(),
            newest_ms: chunk.first().map(|entry| entry.added_at_ms).unwrap_or(0),
            oldest_ms: chunk.last().map(|entry| entry.added_at_ms).unwrap_or(0),
        };
        pages.push((meta, bytes));
        for entry in chunk {
            members.insert(entry.id.clone(), page_id.clone());
        }
    }
    let manifest = CatalogManifest {
        protocol: SYNC_PROTOCOL,
        library_id: snapshot.library_id.clone(),
        catalog_version: CATALOG_VERSION,
        epoch: epoch.clone(),
        page_size: CATALOG_PAGE_SIZE,
        pages: pages.iter().map(|(meta, _)| meta.clone()).collect(),
    };
    let report = CatalogRebuildReport {
        entries: members.len(),
        pages: manifest.pages.len(),
    };
    Ok(PreparedCatalog {
        library_id: snapshot.library_id.clone(),
        epoch,
        previews,
        pages: pages
            .into_iter()
            .map(|(meta, bytes)| (meta.key, bytes))
            .collect(),
        members,
        manifest_bytes: serialize_manifest(&manifest)?,
        report,
    })
}

fn rebuild_full_catalog(
    ff: &crate::backend::Fullfold,
    storage: &dyn SyncStorage,
    batch_versions: Option<&BTreeMap<String, String>>,
    writes: &mut CatalogWrites<'_>,
) -> Result<CatalogRebuildReport> {
    let snapshot = capture_full_snapshot(ff)?;
    let library_id = snapshot.library_id.clone();
    let mut attempts = 0usize;
    loop {
        ensure_remote_history_pulled(storage, &snapshot)?;
        let current = storage.get_with_version(CATALOG_MANIFEST_KEY)?;
        let existing_manifest = match &current {
            Some(versioned) => Some(parse_manifest(&versioned.bytes, &library_id)?),
            None => None,
        };
        let prepared = prepare_rebuild_from_snapshot(
            &snapshot,
            storage,
            existing_manifest.as_ref(),
            batch_versions,
        )?;
        prepared.write_objects(storage, writes)?;
        let expected = current.as_ref().map(|versioned| versioned.version.as_str());
        match storage.put_if_version(CATALOG_MANIFEST_KEY, &prepared.manifest_bytes, expected)? {
            ConditionalPut::Written { .. } => {
                writes.written();
                return Ok(prepared.report);
            }
            ConditionalPut::Conflict => {
                attempts += 1;
                if attempts >= MAX_CATALOG_COMMIT_ATTEMPTS {
                    return Err(CoreError::Corrupt(
                        "轻量目录重建并发冲突，重试次数已耗尽".to_string(),
                    ));
                }
            }
        }
    }
}

pub(crate) fn publish_catalog_after_batch(
    ff: &crate::backend::Fullfold,
    storage: &dyn SyncStorage,
    batch: &crate::sync::RemoteBatch,
    progress: &mut dyn FnMut(CloudSyncCatalogProgress),
) -> Result<()> {
    let snapshot = capture_batch_snapshot(ff, batch)?;
    if snapshot.changes.is_empty() && snapshot.purged.is_empty() {
        return Ok(());
    }
    let versions: BTreeMap<String, String> = snapshot
        .changes
        .iter()
        .map(|(id, (version, _))| (id.clone(), version.clone()))
        .collect();
    let mut attempts = 0usize;
    let mut writes = CatalogWrites::new(progress);
    loop {
        let current = storage.get_with_version(CATALOG_MANIFEST_KEY)?;
        let Some(versioned) = current else {
            rebuild_full_catalog(ff, storage, Some(&versions), &mut writes)?;
            return Ok(());
        };
        let manifest = parse_manifest(&versioned.bytes, &snapshot.library_id)?;
        match incremental_update(
            ff,
            storage,
            &manifest,
            &versioned.version,
            &snapshot.changes,
            &snapshot.purged,
            &snapshot.built,
            &mut writes,
        )? {
            CommitResult::Written => return Ok(()),
            CommitResult::Conflict => {
                attempts += 1;
                if attempts >= MAX_CATALOG_COMMIT_ATTEMPTS {
                    return Err(CoreError::Corrupt(
                        "轻量目录增量发布并发冲突，重试次数已耗尽".to_string(),
                    ));
                }
            }
        }
    }
}

fn incremental_update(
    ff: &crate::backend::Fullfold,
    storage: &dyn SyncStorage,
    manifest: &CatalogManifest,
    expected_version: &str,
    changes: &BTreeMap<String, (String, bool)>,
    purged: &BTreeSet<String>,
    prepared: &BTreeMap<String, BuiltEntry>,
    writes: &mut CatalogWrites<'_>,
) -> Result<CommitResult> {
    let library_id = manifest.library_id.clone();
    let mut slots: Vec<PageSlot> = manifest
        .pages
        .iter()
        .cloned()
        .map(|meta| PageSlot {
            meta,
            page: None,
            dirty: false,
            new_page: false,
        })
        .collect();
    let mut new_previews: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut member_updates: BTreeMap<String, String> = BTreeMap::new();

    for (item_id, (version, affects_content)) in changes {
        let Some(built) = prepared.get(item_id) else {
            continue;
        };
        let added_at_ms = built.entry.added_at_ms;
        let existing_location =
            locate_existing_entry(storage, manifest, &mut slots, item_id, added_at_ms)?;
        let existing_entry = if let Some((page_index, entry_index, _)) = existing_location {
            let entries = page_entries(&mut slots, page_index, storage, &library_id)?;
            Some(entries[entry_index].clone())
        } else {
            None
        };
        let rebuild_content = existing_entry.is_none() || *affects_content;
        let (mut entry, mut preview) = if existing_entry.is_none() && !*affects_content {
            // 元数据快照未预读内容；条目不在远端目录时再短暂加锁补建，避开新草稿。
            let Some(full) = build_entry_on_demand(ff, item_id, version)? else {
                continue;
            };
            (full.entry, full.preview)
        } else {
            (built.entry.clone(), built.preview.clone())
        };
        entry.version = version.clone();
        if !rebuild_content && let Some(previous) = existing_entry.as_ref() {
            entry.preview = previous.preview.clone();
            entry.body = previous.body.clone();
            entry.media = previous.media.clone();
            entry.preview_source = previous.preview_source.clone();
            preview = None;
        }
        if let Some((key, bytes)) = preview {
            new_previews.entry(key).or_insert(bytes);
        }
        if let Some((page_index, entry_index, member_valid)) = existing_location {
            let page_id = slots[page_index].meta.page_id.clone();
            let entries = page_entries(&mut slots, page_index, storage, &library_id)?;
            entries[entry_index] = entry;
            sort_entries(entries);
            slots[page_index].dirty = true;
            refresh_meta_from_entries(&mut slots[page_index]);
            // 成员指针可能是在按范围搜索时找到的，顺手修正；正常改名不改成员指针。
            if !member_valid {
                member_updates.insert(item_id.clone(), page_id);
            }
        } else {
            insert_new_entry(
                &mut slots,
                storage,
                &library_id,
                entry,
                &mut member_updates,
            )?;
        }
    }

    for item_id in purged {
        let Some((page_index, entry_index)) =
            locate_entry_for_purge(storage, manifest, &mut slots, item_id)?
        else {
            continue;
        };
        let entries = page_entries(&mut slots, page_index, storage, &library_id)?;
        if entry_index >= entries.len() || entries[entry_index].id != *item_id {
            continue;
        }
        entries.remove(entry_index);
        slots[page_index].dirty = true;
        refresh_meta_from_entries(&mut slots[page_index]);
    }

    let mut page_puts: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for slot in &mut slots {
        if !slot.dirty && !slot.new_page {
            continue;
        }
        let Some(page) = slot.page.as_ref() else {
            continue;
        };
        if page.entries.is_empty() {
            // 整页条目已清空：从清单移除，不写入空页对象。
            continue;
        }
        let mut page = slot.page.take().expect("checked page");
        sort_entries(&mut page.entries);
        let bytes = serialize_page(&page)?;
        slot.page = Some(page);
        refresh_meta_from_entries(slot);
        let sha256 = sha256_hex(&bytes);
        let key = format!("{CATALOG_PAGES_PREFIX}{sha256}.json");
        slot.meta.key = key.clone();
        slot.meta.sha256 = sha256;
        slot.meta.bytes = bytes.len() as u64;
        page_puts.insert(key, bytes);
    }
    writes.begin(new_previews.len() + page_puts.len() + member_updates.len());
    put_previews(storage, &new_previews, writes)?;
    for (key, bytes) in &page_puts {
        writes.put(storage, key, bytes)?;
    }
    for (item_id, page_id) in &member_updates {
        let member = CatalogMember {
            protocol: SYNC_PROTOCOL,
            library_id: library_id.clone(),
            catalog_version: CATALOG_VERSION,
            epoch: manifest.epoch.clone(),
            page_id: page_id.clone(),
        };
        writes.put(storage, &member_key(item_id), &serialize_member(&member)?)?;
    }
    let next_manifest = CatalogManifest {
        protocol: manifest.protocol,
        library_id: manifest.library_id.clone(),
        catalog_version: manifest.catalog_version,
        epoch: manifest.epoch.clone(),
        page_size: manifest.page_size,
        pages: slots
            .into_iter()
            .filter(|slot| !slot.page.as_ref().is_some_and(|page| page.entries.is_empty()))
            .map(|slot| slot.meta)
            .collect(),
    };
    let manifest_bytes = serialize_manifest(&next_manifest)?;
    match storage.put_if_version(
        CATALOG_MANIFEST_KEY,
        &manifest_bytes,
        Some(expected_version),
    )? {
        ConditionalPut::Written { .. } => {
            writes.written();
            Ok(CommitResult::Written)
        }
        ConditionalPut::Conflict => Ok(CommitResult::Conflict),
    }
}

fn insert_new_entry(
    slots: &mut Vec<PageSlot>,
    storage: &dyn SyncStorage,
    library_id: &str,
    entry: CatalogEntry,
    member_updates: &mut BTreeMap<String, String>,
) -> Result<()> {
    if slots.is_empty() {
        let page_id = new_id("pg");
        let mut slot = PageSlot::new(page_id.clone());
        slot.page = Some(CatalogPage {
            protocol: SYNC_PROTOCOL,
            library_id: library_id.to_string(),
            catalog_version: CATALOG_VERSION,
            page_id: page_id.clone(),
            entries: vec![entry.clone()],
        });
        slot.dirty = true;
        refresh_meta_from_entries(&mut slot);
        slots.push(slot);
        member_updates.insert(entry.id, page_id);
        return Ok(());
    }
    // 找到新条目应落入的第一页：该页最旧条目仍新于新条目，或范围跨越其时间。
    let mut target = None;
    for (index, slot) in slots.iter().enumerate() {
        if entry.added_at_ms >= slot.meta.oldest_ms {
            target = Some(index);
            break;
        }
    }
    let target = target.unwrap_or(slots.len() - 1);
    load_slot(slots, target, storage, library_id)?;
    if slots[target]
        .page
        .as_ref()
        .is_some_and(|page| page.entries.len() < CATALOG_PAGE_SIZE)
    {
        if let Some(page) = slots[target].page.as_mut() {
            page.entries.push(entry.clone());
            sort_entries(&mut page.entries);
        }
        slots[target].dirty = true;
        refresh_meta_from_entries(&mut slots[target]);
        member_updates.insert(entry.id, slots[target].meta.page_id.clone());
        return Ok(());
    }
    let mut merged = slots[target].page.as_ref().expect("loaded").entries.clone();
    merged.push(entry.clone());
    sort_entries(&mut merged);
    let extreme_front = target == 0 && merged.first().is_some_and(|first| first.id == entry.id);
    let extreme_back =
        target + 1 == slots.len() && merged.last().is_some_and(|last| last.id == entry.id);
    if extreme_front || extreme_back {
        let page_id = new_id("pg");
        let mut slot = PageSlot::new(page_id.clone());
        slot.page = Some(CatalogPage {
            protocol: SYNC_PROTOCOL,
            library_id: library_id.to_string(),
            catalog_version: CATALOG_VERSION,
            page_id: page_id.clone(),
            entries: vec![entry.clone()],
        });
        slot.dirty = true;
        refresh_meta_from_entries(&mut slot);
        let insert_at = if extreme_front { target } else { target + 1 };
        slots.insert(insert_at, slot);
        member_updates.insert(entry.id, page_id);
        return Ok(());
    }
    let split_at = merged.len() / 2;
    let second_entries = merged.split_off(split_at);
    slots[target].page.as_mut().expect("loaded").entries = merged;
    slots[target].dirty = true;
    refresh_meta_from_entries(&mut slots[target]);
    let new_page_id = new_id("pg");
    let mut new_slot = PageSlot::new(new_page_id.clone());
    new_slot.page = Some(CatalogPage {
        protocol: SYNC_PROTOCOL,
        library_id: library_id.to_string(),
        catalog_version: CATALOG_VERSION,
        page_id: new_page_id.clone(),
        entries: second_entries.clone(),
    });
    new_slot.dirty = true;
    for moved in &second_entries {
        member_updates.insert(moved.id.clone(), new_page_id.clone());
    }
    refresh_meta_from_entries(&mut new_slot);
    slots.insert(target + 1, new_slot);
    Ok(())
}

/// 写端重建入口：从当前已提交本地图库重建共享轻量目录（跳过尚未提交的待发/隔离项）。
impl crate::backend::Fullfold {
    /// 重建远端共享轻量目录；只读端首次打开只需清单/分页/小预览，不需要重放历史批次。
    pub fn sync_rebuild_catalog(&self, storage: &dyn SyncStorage) -> Result<CatalogRebuildReport> {
        let _sync = crate::sync::lock::acquire_library_sync(self, "重建目录")?;
        if !SyncStore::exists(self.meta_path()) {
            return Err(CoreError::Unsupported(
                "同步未显式启用：无法重建共享目录".to_string(),
            ));
        }
        rebuild_full_catalog(self, storage, None, &mut CatalogWrites::new(&mut |_| {}))
    }
}
