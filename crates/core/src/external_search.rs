//! 外部图片（本机文件夹 / Quiet / Obsidian）的可删重建搜索索引。
//!
//! 硬边界：
//! - 索引文件位于当前 Fullfold 库 `<meta_dir>/cache/external-search.db`，属于可删除重建的
//!   派生缓存；标签真相源仍是库内 `<meta_dir>/external-tags.json`，身份与内容校验沿用
//!   [`crate::external_tags`]，绝不写入任何外部文件或文件夹。
//! - 只索引图片文件名、Fullfold 标签、所属文件夹名与仓库名；不读取笔记正文、不继承笔记标签，
//!   不索引 Apple / iCloud 照片（由调用方排除）。
//! - 索引同步只遍历目录项与元数据；只有带 Fullfold 标签记录的图片才会按需读取内容核对
//!   SHA-256（沿用现有标记，防止同名换图误继承），未打标图片、云占位文件绝不打开内容。
//! - 来源离线、撤挂或不可读时由调用方把来源从活跃列表剔除，旧索引行不会被当作结果返回，
//!   也不会触发记录删除。

#[cfg(not(target_family = "wasm"))]
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
#[cfg(not(target_family = "wasm"))]
use std::time::Duration;

#[cfg(not(target_family = "wasm"))]
use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension};

#[cfg(not(target_family = "wasm"))]
use crate::api::{CoreError, Result};
use crate::config::settings::ExternalRepoKind;
#[cfg(not(target_family = "wasm"))]
use crate::external_tags::{
    probe_local_image, ExternalTagStore, ProbeIssue, StoredImageTags,
};
use crate::meta_dir;
#[cfg(not(target_family = "wasm"))]
use crate::quiet_gallery::is_image_ext;
#[cfg(not(target_family = "wasm"))]
use crate::util::{normalize_tags, now_ms};

/// 可删重建的外部搜索索引文件名（位于 `<meta_dir>/cache/` 下）。
pub const SEARCH_INDEX_FILE: &str = "external-search.db";
#[cfg(not(target_family = "wasm"))]
const SCHEMA_VERSION: &str = "1";
#[cfg(not(target_family = "wasm"))]
const MAX_SCAN_DEPTH: usize = 32;
#[cfg(not(target_family = "wasm"))]
const MAX_SCAN_ENTRIES: usize = 200_000;
#[cfg(not(target_family = "wasm"))]
const DEFAULT_PAGE_LIMIT: usize = 50_000;

/// 当前库的外部搜索索引路径。
pub fn search_index_path(library_root: &Path) -> PathBuf {
    meta_dir(library_root)
        .join("cache")
        .join(SEARCH_INDEX_FILE)
}

/// 一个参与外部搜索索引的来源（仓库）身份。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalSearchSource {
    /// 来源标识（由实际扫描根规范化路径哈希得到，与外部标签来源同一口径）。
    pub source_id: String,
    /// 侧栏/设置里的仓库稳定 id。
    pub repo_id: String,
    /// 仓库显示名（搜索字段之一）。
    pub repo_name: String,
    /// 仓库类型；Apple 照片不会进入索引。
    pub kind: ExternalRepoKind,
    /// 实际扫描根（用于拼文件路径与标签核对）。
    pub root: PathBuf,
    /// 仓库根（用于把扫描根前缀并入所属文件夹展示；与 `root` 相同表示无额外前缀）。
    pub display_base: PathBuf,
}

/// 外部图片搜索查询条件。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExternalSearchQuery {
    /// 搜索词：按空白分词，逐词同时满足；只匹配图片文件名、Fullfold 标签、所属文件夹名与仓库名。
    pub text: String,
    /// 同时满足（AND）的 Fullfold 标签（自动归一化）。
    pub tags: Vec<String>,
    /// 允许的来源类型；空表示本机文件夹 / Quiet / Obsidian 全部。
    pub kinds: Vec<ExternalRepoKind>,
    /// 允许的扩展名（小写、不带点）；空表示不限。
    pub exts: Vec<String>,
}

/// 外部搜索命中的单张图片。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalSearchHit {
    /// 来源标识。
    pub source_id: String,
    /// 仓库稳定 id。
    pub repo_id: String,
    /// 仓库显示名。
    pub repo_name: String,
    /// 仓库类型。
    pub kind: ExternalRepoKind,
    /// 实际扫描根（用于解析路径与缩略图）。
    pub root: PathBuf,
    /// 相对扫描根的路径（`/` 分隔）。
    pub rel: String,
    /// 文件名（含扩展名）。
    pub name: String,
    /// 去扩展名标题。
    pub title: String,
    /// 所属文件夹展示路径（含仓库内前缀，`/` 分隔；可为空）。
    pub folder: String,
    /// 小写扩展名（不带点）。
    pub ext: String,
    /// 经核对可见的 Fullfold 标签（小写去重）。
    pub tags: Vec<String>,
    /// 文件修改时间（Unix 毫秒）。
    pub mtime_ms: i64,
    /// 文件字节数。
    pub bytes: u64,
    /// 像素宽（索引阶段不打开未打标原图，未知为 0）。
    pub width: u32,
    /// 像素高（未知为 0）。
    pub height: u32,
}

/// 外部搜索一页结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExternalSearchPage {
    /// 当前页命中项。
    pub hits: Vec<ExternalSearchHit>,
    /// 满足条件的命中总数。
    pub total: usize,
}

#[cfg(not(target_family = "wasm"))]
impl ExternalSearchPage {
    /// 为当前页内尺寸缺失的本地外部图片按需补齐文件头尺寸（只读、不遍历目录）。
    ///
    /// 仅处理本机文件夹 / Quiet / Obsidian 命中：安全解析来源根与相对路径，跳过云端占位、
    /// 符号链接、越界路径、缺失/不可读文件与坏图，未知尺寸保持 0；Eagle 与 Apple 来源
    /// 不读本地文件。只改页内已有命中的宽高，顺序、范围与 `total` 语义不变。
    pub fn fill_missing_local_dimensions(&mut self) {
        for hit in &mut self.hits {
            if hit.width > 0 && hit.height > 0 {
                continue;
            }
            if matches!(
                hit.kind,
                ExternalRepoKind::Eagle | ExternalRepoKind::ApplePhotos
            ) {
                continue;
            }
            let Some((width, height)) =
                crate::external_tags::local_image_dimensions(&hit.root, &hit.rel)
            else {
                continue;
            };
            if width > 0 && height > 0 {
                hit.width = width;
                hit.height = height;
            }
        }
    }
}

/// 可删重建的外部图片搜索索引（SQLite + FTS5 trigram）。
#[cfg(not(target_family = "wasm"))]
pub struct ExternalSearchIndex {
    conn: Connection,
}

#[cfg(not(target_family = "wasm"))]
impl ExternalSearchIndex {
    /// 打开（必要时创建/升级）索引；索引可随时删除后重建。
    pub fn open(library_root: &Path) -> Result<Self> {
        let path = search_index_path(library_root);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(&path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(
            "PRAGMA cache_size=-65536;
             PRAGMA mmap_size=268435456;
             PRAGMA temp_store=MEMORY;",
        )?;
        let mut index = Self { conn };
        index.init_schema()?;
        Ok(index)
    }

    fn init_schema(&mut self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS sources (
                source_id TEXT PRIMARY KEY,
                repo_id TEXT NOT NULL,
                repo_name TEXT NOT NULL,
                kind TEXT NOT NULL,
                root TEXT NOT NULL,
                display_base TEXT NOT NULL,
                indexed_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS items (
                rowid INTEGER PRIMARY KEY,
                source_id TEXT NOT NULL,
                rel TEXT NOT NULL,
                name TEXT NOT NULL,
                title TEXT NOT NULL,
                ext TEXT NOT NULL,
                folder TEXT NOT NULL,
                mtime INTEGER NOT NULL,
                bytes INTEGER NOT NULL,
                width INTEGER NOT NULL DEFAULT 0,
                height INTEGER NOT NULL DEFAULT 0,
                search TEXT NOT NULL,
                UNIQUE (source_id, rel)
            );
            CREATE INDEX IF NOT EXISTS idx_ext_items_source ON items(source_id);
            CREATE INDEX IF NOT EXISTS idx_ext_items_mtime ON items(mtime DESC);
            CREATE TABLE IF NOT EXISTS item_tags (
                source_id TEXT NOT NULL,
                rel TEXT NOT NULL,
                tag TEXT NOT NULL,
                PRIMARY KEY (source_id, rel, tag)
            );
            CREATE INDEX IF NOT EXISTS idx_ext_tags_tag ON item_tags(tag);
            CREATE INDEX IF NOT EXISTS idx_ext_tags_tag_source ON item_tags(tag, source_id, rel);
            CREATE VIRTUAL TABLE IF NOT EXISTS items_fts USING fts5(
                search,
                content='items',
                content_rowid='rowid',
                tokenize='trigram'
            );
            CREATE TRIGGER IF NOT EXISTS items_ai AFTER INSERT ON items BEGIN
                INSERT INTO items_fts(rowid, search) VALUES (new.rowid, new.search);
            END;
            CREATE TRIGGER IF NOT EXISTS items_ad AFTER DELETE ON items BEGIN
                INSERT INTO items_fts(items_fts, rowid, search)
                    VALUES ('delete', old.rowid, old.search);
            END;
            CREATE TRIGGER IF NOT EXISTS items_au AFTER UPDATE ON items BEGIN
                INSERT INTO items_fts(items_fts, rowid, search)
                    VALUES ('delete', old.rowid, old.search);
                INSERT INTO items_fts(rowid, search) VALUES (new.rowid, new.search);
            END;
            "#,
        )?;
        let version: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key='schema_version'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if version.as_deref() != Some(SCHEMA_VERSION) {
            self.conn.execute_batch(
                "DROP TRIGGER IF EXISTS items_ai;
                 DROP TRIGGER IF EXISTS items_ad;
                 DROP TRIGGER IF EXISTS items_au;
                 DROP TABLE IF EXISTS items_fts;
                 DROP TABLE IF EXISTS item_tags;
                 DROP TABLE IF EXISTS items;
                 DROP TABLE IF EXISTS sources;
                 DELETE FROM meta;",
            )?;
            self.init_schema_fresh()?;
        }
        Ok(())
    }

    fn init_schema_fresh(&mut self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS sources (
                source_id TEXT PRIMARY KEY,
                repo_id TEXT NOT NULL,
                repo_name TEXT NOT NULL,
                kind TEXT NOT NULL,
                root TEXT NOT NULL,
                display_base TEXT NOT NULL,
                indexed_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS items (
                rowid INTEGER PRIMARY KEY,
                source_id TEXT NOT NULL,
                rel TEXT NOT NULL,
                name TEXT NOT NULL,
                title TEXT NOT NULL,
                ext TEXT NOT NULL,
                folder TEXT NOT NULL,
                mtime INTEGER NOT NULL,
                bytes INTEGER NOT NULL,
                width INTEGER NOT NULL DEFAULT 0,
                height INTEGER NOT NULL DEFAULT 0,
                search TEXT NOT NULL,
                UNIQUE (source_id, rel)
            );
            CREATE INDEX IF NOT EXISTS idx_ext_items_source ON items(source_id);
            CREATE INDEX IF NOT EXISTS idx_ext_items_mtime ON items(mtime DESC);
            CREATE TABLE IF NOT EXISTS item_tags (
                source_id TEXT NOT NULL,
                rel TEXT NOT NULL,
                tag TEXT NOT NULL,
                PRIMARY KEY (source_id, rel, tag)
            );
            CREATE INDEX IF NOT EXISTS idx_ext_tags_tag ON item_tags(tag);
            CREATE INDEX IF NOT EXISTS idx_ext_tags_tag_source ON item_tags(tag, source_id, rel);
            CREATE VIRTUAL TABLE IF NOT EXISTS items_fts USING fts5(
                search,
                content='items',
                content_rowid='rowid',
                tokenize='trigram'
            );
            CREATE TRIGGER IF NOT EXISTS items_ai AFTER INSERT ON items BEGIN
                INSERT INTO items_fts(rowid, search) VALUES (new.rowid, new.search);
            END;
            CREATE TRIGGER IF NOT EXISTS items_ad AFTER DELETE ON items BEGIN
                INSERT INTO items_fts(items_fts, rowid, search)
                    VALUES ('delete', old.rowid, old.search);
            END;
            CREATE TRIGGER IF NOT EXISTS items_au AFTER UPDATE ON items BEGIN
                INSERT INTO items_fts(items_fts, rowid, search)
                    VALUES ('delete', old.rowid, old.search);
                INSERT INTO items_fts(rowid, search) VALUES (new.rowid, new.search);
            END;
            INSERT OR REPLACE INTO meta(key, value) VALUES('schema_version', '1');
            "#,
        )?;
        Ok(())
    }

    /// 同步一个来源：只读遍历扫描根并重建该来源的索引行（标签仅在内容核对通过时写入）。
    ///
    /// 根目录不可用/不可读时返回错误且保留原索引行（由调用方把该来源从活跃列表剔除，
    /// 结果随之隐藏，不当成删除记录）。不打开任何未打标图片文件。
    pub fn sync_source(
        &mut self,
        source: &ExternalSearchSource,
        store: &ExternalTagStore,
    ) -> Result<usize> {
        if source.kind == ExternalRepoKind::Eagle {
            // Eagle 使用按需内存目录，绝不写入磁盘搜索索引/缓存。
            return Err(CoreError::Unsupported(
                "Eagle 图库不写入外部搜索索引".to_string(),
            ));
        }
        let meta = std::fs::metadata(&source.root).map_err(|e| {
            CoreError::NotFound(format!("外部来源不可用（{}）：{e}", source.root.display()))
        })?;
        if !meta.is_dir() {
            return Err(CoreError::NotFound(format!(
                "外部来源不是文件夹：{}",
                source.root.display()
            )));
        }
        // 目录不可读（权限/断盘）时直接失败，不删除旧索引。
        std::fs::read_dir(&source.root)
            .map_err(|e| CoreError::Io(std::io::Error::new(e.kind(), format!("外部来源不可读：{e}"))))?;

        let stored = stored_tag_map(store.stored_tags_for_source(&source.source_id));
        let kind = source.kind;
        let mut rows: Vec<IndexedRow> = Vec::new();
        let mut seen = 0usize;
        for entry in walkdir::WalkDir::new(&source.root)
            .follow_links(false)
            .max_depth(MAX_SCAN_DEPTH)
            .into_iter()
            .filter_entry(|entry| {
                entry.depth() == 0
                    || (keep_entry(entry) && !crate::external_presets::entry_is_link_boundary(entry))
            })
            .flatten()
        {
            seen += 1;
            if seen > MAX_SCAN_ENTRIES {
                break;
            }
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            if path
                .file_name()
                .map(|name| name.to_string_lossy().starts_with('.'))
                .unwrap_or(false)
            {
                continue;
            }
            let ext = path
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !is_image_ext(&ext) {
                continue;
            }
            let Some(rel) = rel_string(&source.root, path) else {
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let title = Path::new(&name)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .filter(|stem| !stem.is_empty())
                .unwrap_or(&name)
                .to_string();
            let folder = display_folder(source, &rel);
            let tags = verified_tags(&source.root, &rel, stored.get(&rel));
            let search = build_search_text(&name, &folder, &source.repo_name, &tags);
            rows.push(IndexedRow {
                rel,
                name,
                title,
                ext,
                folder,
                mtime_ms: mtime_ms(&meta),
                bytes: meta.len(),
                tags,
                search,
            });
        }
        self.replace_source_rows(source, &rows)?;
        let _ = kind;
        Ok(rows.len())
    }

    fn replace_source_rows(
        &mut self,
        source: &ExternalSearchSource,
        rows: &[IndexedRow],
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM items WHERE source_id = ?1",
            params![source.source_id],
        )?;
        tx.execute(
            "DELETE FROM item_tags WHERE source_id = ?1",
            params![source.source_id],
        )?;
        tx.execute(
            "INSERT INTO sources(source_id, repo_id, repo_name, kind, root, display_base, indexed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(source_id) DO UPDATE SET
               repo_id = excluded.repo_id,
               repo_name = excluded.repo_name,
               kind = excluded.kind,
               root = excluded.root,
               display_base = excluded.display_base,
               indexed_at = excluded.indexed_at",
            params![
                source.source_id,
                source.repo_id,
                source.repo_name,
                source.kind.as_str(),
                source.root.to_string_lossy(),
                source.display_base.to_string_lossy(),
                now_ms(),
            ],
        )?;
        {
            let mut insert_item = tx.prepare_cached(
                "INSERT INTO items(source_id, rel, name, title, ext, folder, mtime, bytes, width, height, search)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, 0, ?9)",
            )?;
            let mut insert_tag = tx.prepare_cached(
                "INSERT OR IGNORE INTO item_tags(source_id, rel, tag) VALUES (?1, ?2, ?3)",
            )?;
            for row in rows {
                insert_item.execute(params![
                    source.source_id,
                    row.rel,
                    row.name,
                    row.title,
                    row.ext,
                    row.folder,
                    row.mtime_ms,
                    row.bytes as i64,
                    row.search,
                ])?;
                for tag in &row.tags {
                    insert_tag.execute(params![source.source_id, row.rel, tag])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// 标签改写后增量更新单张已知记录的索引标签与搜索文本。
    ///
    /// 来源尚未建索引/该图尚未同步时（全新库首次直接打标），仍只写入这条已知记录的
    /// `item_tags`，让统一标签计数立即正确；不扫描来源或整库。搜索仍只命中已同步的
    /// `items` 行，之后正常同步来源时会整体重建该来源索引。
    pub fn update_item_tags(
        &mut self,
        source_id: &str,
        rel: &str,
        tags: &[String],
    ) -> Result<()> {
        let normalized = normalize_tags(tags);
        let tx = self.conn.transaction()?;
        let row: Option<(String, String, String)> = tx
            .query_row(
                "SELECT i.name, i.folder, s.repo_name
                 FROM items i JOIN sources s ON s.source_id = i.source_id
                 WHERE i.source_id = ?1 AND i.rel = ?2",
                params![source_id, rel],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        tx.execute(
            "DELETE FROM item_tags WHERE source_id = ?1 AND rel = ?2",
            params![source_id, rel],
        )?;
        for tag in &normalized {
            tx.execute(
                "INSERT OR IGNORE INTO item_tags(source_id, rel, tag) VALUES (?1, ?2, ?3)",
                params![source_id, rel, tag],
            )?;
        }
        if let Some((name, folder, repo_name)) = row {
            let search = build_search_text(&name, &folder, &repo_name, &normalized);
            tx.execute(
                "UPDATE items SET search = ?1 WHERE source_id = ?2 AND rel = ?3",
                params![search, source_id, rel],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// 全局删除标签后，从所有外部索引行去掉该标签并刷新搜索文本。
    pub fn remove_tag_everywhere(&mut self, tag: &str) -> Result<usize> {
        let Some(normalized) = crate::external_tags::normalize_tag_name(tag) else {
            return Ok(0);
        };
        let tx = self.conn.transaction()?;
        let pairs: Vec<(String, String, String, String, String)> = {
            let mut stmt = tx.prepare(
                "SELECT i.source_id, i.rel, i.name, i.folder, s.repo_name
                 FROM item_tags t
                 JOIN items i ON i.source_id = t.source_id AND i.rel = t.rel
                 JOIN sources s ON s.source_id = i.source_id
                 WHERE t.tag = ?1",
            )?;
            let rows = stmt.query_map(params![normalized], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let changed = pairs.len();
        // 一并清理尚未同步来源的已知记录标签（orphan item_tags），避免统一计数残留。
        tx.execute(
            "DELETE FROM item_tags WHERE tag = ?1",
            params![normalized],
        )?;
        for (source_id, rel, name, folder, repo_name) in pairs {
            let tags = tags_for(&tx, &source_id, &rel)?;
            let search = build_search_text(&name, &folder, &repo_name, &tags);
            tx.execute(
                "UPDATE items SET search = ?1 WHERE source_id = ?2 AND rel = ?3",
                params![search, source_id, rel],
            )?;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// 移除某个来源的索引行（仓库被用户移除时调用；不影响持久标签记录文件）。
    pub fn drop_source(&mut self, source_id: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM items WHERE source_id = ?1", params![source_id])?;
        tx.execute("DELETE FROM item_tags WHERE source_id = ?1", params![source_id])?;
        tx.execute("DELETE FROM sources WHERE source_id = ?1", params![source_id])?;
        tx.commit()?;
        Ok(())
    }

    /// 来源最近一次同步时间（Unix 毫秒）；未同步过返回 `None`。
    pub fn source_indexed_at(&self, source_id: &str) -> Result<Option<i64>> {
        let value: Option<i64> = self
            .conn
            .query_row(
                "SELECT indexed_at FROM sources WHERE source_id = ?1",
                params![source_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value)
    }

    /// 汇总活跃外部来源的已验证标签计数（复用索引，不读盘、不重扫）。
    ///
    /// 返回 `标签 → 图片数`；同一张图片的多个标签分别计数，调用方按标签与内部计数相加。
    pub fn tag_counts(&self, active_source_ids: &[String]) -> Result<HashMap<String, usize>> {
        let mut active: Vec<&str> = Vec::new();
        for id in active_source_ids {
            if !active.contains(&id.as_str()) {
                active.push(id.as_str());
            }
        }
        let mut out: HashMap<String, usize> = HashMap::new();
        if active.is_empty() {
            return Ok(out);
        }
        let sql = format!(
            "SELECT tag, COUNT(*) FROM item_tags WHERE source_id IN ({}) GROUP BY tag",
            placeholders(active.len())
        );
        let values: Vec<Value> = active.into_iter().map(|id| Value::Text(id.to_string())).collect();
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(values.iter()), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (tag, count) = row?;
            out.insert(tag, count.max(0) as usize);
        }
        Ok(out)
    }

    /// 查询外部图片；只返回 `active_source_ids` 中仍挂载可读的来源。
    pub fn search(
        &self,
        query: &ExternalSearchQuery,
        active_source_ids: &[String],
        limit: usize,
        offset: usize,
    ) -> Result<ExternalSearchPage> {
        let mut active_ids: HashSet<&str> = HashSet::new();
        for id in active_source_ids {
            active_ids.insert(id.as_str());
        }
        if active_ids.is_empty() {
            return Ok(ExternalSearchPage::default());
        }

        // 来源类型过滤在 Rust 侧应用，主查询不再连接 sources 小表，避免大结果集上
        // 每行重复探测来源索引拖慢计数与分页。
        let allowed_kinds: Option<Vec<ExternalRepoKind>> = if query.kinds.is_empty() {
            None
        } else {
            let mut kinds: Vec<ExternalRepoKind> = Vec::new();
            for kind in &query.kinds {
                if *kind != ExternalRepoKind::ApplePhotos
                    && *kind != ExternalRepoKind::Eagle
                    && !kinds.contains(kind)
                {
                    kinds.push(*kind);
                }
            }
            if kinds.is_empty() {
                // 明确只选 Apple/Eagle（不走磁盘索引）时结果必须为空，不能退化成不限来源。
                return Ok(ExternalSearchPage::default());
            }
            Some(kinds)
        };
        struct SourceMeta {
            repo_id: String,
            repo_name: String,
            kind: ExternalRepoKind,
            root: PathBuf,
        }
        let mut sources: HashMap<String, SourceMeta> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT source_id, repo_id, repo_name, kind, root FROM sources")?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })?;
            for row in rows {
                let (source_id, repo_id, repo_name, kind_wire, root) = row?;
                if !active_ids.contains(source_id.as_str()) {
                    continue;
                }
                let kind = ExternalRepoKind::from_wire(&kind_wire);
                if matches!(kind, ExternalRepoKind::ApplePhotos | ExternalRepoKind::Eagle) {
                    continue;
                }
                if let Some(allowed) = &allowed_kinds {
                    // 四类本地目录预设（Logseq / 思源 / 截图 / Telegram 已另存）与「本机文件夹」
                    // 同属文件夹来源组：筛选本机文件夹时必须一并命中。
                    let group = |k: ExternalRepoKind| match k {
                        ExternalRepoKind::Logseq
                        | ExternalRepoKind::SiYuan
                        | ExternalRepoKind::Screenshots
                        | ExternalRepoKind::Telegram => ExternalRepoKind::Folder,
                        other => other,
                    };
                    if !allowed.iter().any(|candidate| group(*candidate) == group(kind)) {
                        continue;
                    }
                }
                sources.insert(
                    source_id,
                    SourceMeta {
                        repo_id,
                        repo_name,
                        kind,
                        root: PathBuf::from(root),
                    },
                );
            }
        }
        if sources.is_empty() {
            return Ok(ExternalSearchPage::default());
        }
        let mut active_sources: Vec<&String> = sources.keys().collect();
        active_sources.sort();

        let mut from_sql = String::from("items i");
        let mut where_parts: Vec<String> = Vec::new();
        let mut values: Vec<Value> = Vec::new();
        where_parts.push(format!(
            "i.source_id IN ({})",
            placeholders(active_sources.len())
        ));
        values.extend(active_sources.into_iter().map(|id| Value::Text(id.clone())));

        let exts: Vec<String> = query
            .exts
            .iter()
            .map(|ext| ext.trim().trim_start_matches('.').to_lowercase())
            .filter(|ext| !ext.is_empty())
            .collect();
        if !exts.is_empty() {
            where_parts.push(format!("i.ext IN ({})", placeholders(exts.len())));
            values.extend(exts.into_iter().map(Value::Text));
        }

        let tokens: Vec<String> = query
            .text
            .trim()
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        for token in &tokens {
            if token.chars().count() >= 3 {
                where_parts.push(
                    "i.rowid IN (SELECT rowid FROM items_fts WHERE items_fts MATCH ?)".to_string(),
                );
                values.push(Value::Text(format!(
                    "\"{}\"",
                    token.replace('"', "\"\"")
                )));
            } else {
                where_parts.push("i.search LIKE ? ESCAPE '\\'".to_string());
                values.push(Value::Text(format!("%{}%", escape_like(token))));
            }
        }

        // 标签条件从标签覆盖索引出发连接图片行，避免对全表逐行做 EXISTS 探测。
        let tags = normalize_tags(&query.tags);
        if !tags.is_empty() {
            from_sql = String::from(
                "item_tags t0 JOIN items i ON i.source_id = t0.source_id AND i.rel = t0.rel",
            );
            for idx in 1..tags.len() {
                from_sql.push_str(&format!(
                    " JOIN item_tags t{idx} ON t{idx}.source_id = t0.source_id AND t{idx}.rel = t0.rel"
                ));
            }
            for (idx, tag) in tags.into_iter().enumerate() {
                where_parts.push(format!("t{idx}.tag = ?"));
                values.push(Value::Text(tag));
            }
        }

        let where_sql = where_parts.join(" AND ");
        let from_where = format!("FROM {from_sql} WHERE {where_sql}");
        let limit = if limit == 0 { DEFAULT_PAGE_LIMIT } else { limit };
        let page_sql = format!(
            "SELECT i.source_id, i.rel, i.name, i.title, i.ext, i.folder, i.mtime, i.bytes,
                    i.width, i.height, COUNT(*) OVER() AS total
             {from_where}
             ORDER BY i.mtime DESC, i.rel ASC
             LIMIT ? OFFSET ?"
        );
        let mut page_values = values.clone();
        page_values.push(Value::Integer(limit as i64));
        page_values.push(Value::Integer(offset as i64));
        struct RawHit {
            source_id: String,
            rel: String,
            name: String,
            title: String,
            ext: String,
            folder: String,
            mtime_ms: i64,
            bytes: u64,
            width: u32,
            height: u32,
            total: i64,
        }
        let raw: Vec<RawHit> = {
            let mut stmt = self.conn.prepare(&page_sql)?;
            let rows = stmt.query_map(params_from_iter(page_values.iter()), |row| {
                Ok(RawHit {
                    source_id: row.get(0)?,
                    rel: row.get(1)?,
                    name: row.get(2)?,
                    title: row.get(3)?,
                    ext: row.get(4)?,
                    folder: row.get(5)?,
                    mtime_ms: row.get(6)?,
                    bytes: row.get::<_, i64>(7)?.max(0) as u64,
                    width: row.get::<_, i64>(8)?.max(0) as u32,
                    height: row.get::<_, i64>(9)?.max(0) as u32,
                    total: row.get(10)?,
                })
            })?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        // 页查询用窗口计数一次扫描同时得到总数；只有空页（如 offset 越界）才补一次
        // 纯计数查询以保持 total 准确。
        let total = match raw.first() {
            Some(first) => first.total,
            None => {
                let count_sql = format!("SELECT COUNT(*) {from_where}");
                self.conn
                    .query_row(&count_sql, params_from_iter(values.iter()), |row| row.get(0))?
            }
        };

        let hit_rows: Vec<(String, String)> = raw
            .iter()
            .map(|row| (row.source_id.clone(), row.rel.clone()))
            .collect();
        let mut tags_map = load_tags_for_hits(&self.conn, &hit_rows)?;
        let hits = raw
            .into_iter()
            .map(|row| {
                let key = (row.source_id.clone(), row.rel.clone());
                let tags = tags_map.remove(&key).unwrap_or_default();
                let meta = &sources[&row.source_id];
                ExternalSearchHit {
                    source_id: row.source_id,
                    rel: row.rel,
                    name: row.name,
                    title: row.title,
                    ext: row.ext,
                    folder: row.folder,
                    mtime_ms: row.mtime_ms,
                    bytes: row.bytes,
                    width: row.width,
                    height: row.height,
                    repo_id: meta.repo_id.clone(),
                    repo_name: meta.repo_name.clone(),
                    kind: meta.kind,
                    root: meta.root.clone(),
                    tags,
                }
            })
            .collect();
        Ok(ExternalSearchPage {
            hits,
            total: total.max(0) as usize,
        })
    }
}

#[cfg(not(target_family = "wasm"))]
struct IndexedRow {
    rel: String,
    name: String,
    title: String,
    ext: String,
    folder: String,
    mtime_ms: i64,
    bytes: u64,
    tags: Vec<String>,
    search: String,
}

#[cfg(not(target_family = "wasm"))]
fn stored_tag_map(records: Vec<StoredImageTags>) -> HashMap<String, StoredImageTags> {
    records
        .into_iter()
        .map(|record| (record.rel.clone(), record))
        .collect()
}

/// 只对带标签记录的图片核对内容摘要；未打标、替换、缺失、云占位或不可读都不套用旧标签。
#[cfg(not(target_family = "wasm"))]
fn verified_tags(
    root: &Path,
    rel: &str,
    record: Option<&StoredImageTags>,
) -> Vec<String> {
    let Some(record) = record else {
        return Vec::new();
    };
    if record.tags.is_empty() {
        return Vec::new();
    }
    match probe_local_image(root, rel) {
        Ok(identity) if identity.sha256.eq_ignore_ascii_case(&record.sha256) => {
            normalize_tags(&record.tags)
        }
        Ok(_) | Err(ProbeIssue::Missing) | Err(ProbeIssue::Unavailable(_)) => Vec::new(),
    }
}

#[cfg(not(target_family = "wasm"))]
fn build_search_text(name: &str, folder: &str, repo_name: &str, tags: &[String]) -> String {
    let mut parts: Vec<&str> = Vec::with_capacity(4 + tags.len());
    parts.push(name);
    parts.push(folder);
    parts.push(repo_name);
    for tag in tags {
        parts.push(tag.as_str());
    }
    parts.join(" ").to_lowercase()
}

#[cfg(not(target_family = "wasm"))]
fn display_folder(source: &ExternalSearchSource, rel: &str) -> String {
    let rel_parent = Path::new(rel)
        .parent()
        .map(|parent| parent.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let prefix = source
        .root
        .strip_prefix(&source.display_base)
        .map(|prefix| prefix.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let prefix = prefix.trim_matches('/');
    match (prefix.is_empty(), rel_parent.is_empty()) {
        (true, true) => String::new(),
        (true, false) => rel_parent,
        (false, true) => prefix.to_string(),
        (false, false) => format!("{prefix}/{rel_parent}"),
    }
}

#[cfg(not(target_family = "wasm"))]
fn keep_entry(entry: &walkdir::DirEntry) -> bool {
    if entry.depth() == 0 || !entry.file_type().is_dir() {
        return true;
    }
    let name = entry.file_name().to_string_lossy();
    // Quiet 的图片都在 `.assets/` 下：只放行这个隐藏目录，其余隐藏目录（.git/.obsidian 等）仍跳过。
    if name.starts_with('.') && name != ".assets" {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    !matches!(
        lower.as_str(),
        "node_modules" | "$recycle.bin" | "system volume information" | "lost+found"
    )
}

#[cfg(not(target_family = "wasm"))]
fn rel_string(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

#[cfg(not(target_family = "wasm"))]
fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(not(target_family = "wasm"))]
fn placeholders(count: usize) -> String {
    std::iter::repeat_n("?", count).collect::<Vec<_>>().join(",")
}

#[cfg(not(target_family = "wasm"))]
fn escape_like(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

#[cfg(not(target_family = "wasm"))]
fn tags_for(
    conn: &Connection,
    source_id: &str,
    rel: &str,
) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT tag FROM item_tags WHERE source_id = ?1 AND rel = ?2 ORDER BY tag ASC",
    )?;
    let rows = stmt.query_map(params![source_id, rel], |row| row.get::<_, String>(0))?;
    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
}

#[cfg(not(target_family = "wasm"))]
type HitKey = (String, String);

#[cfg(not(target_family = "wasm"))]
fn load_tags_for_hits(
    conn: &Connection,
    raw: &[(String, String)],
) -> Result<HashMap<HitKey, Vec<String>>> {
    let mut out: HashMap<HitKey, Vec<String>> = HashMap::new();
    let mut by_source: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (source_id, rel) in raw {
        by_source.entry(source_id.as_str()).or_default().push(rel.as_str());
    }
    for (source_id, rels) in by_source {
        let dedup: Vec<&str> = rels
            .into_iter()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        for chunk in dedup.chunks(400) {
            let sql = format!(
                "SELECT rel, tag FROM item_tags WHERE source_id = ? AND rel IN ({}) ORDER BY tag ASC",
                placeholders(chunk.len())
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut values: Vec<Value> = Vec::with_capacity(chunk.len() + 1);
            values.push(Value::Text(source_id.to_string()));
            values.extend(chunk.iter().map(|rel| Value::Text((*rel).to_string())));
            let rows = stmt.query_map(params_from_iter(values.iter()), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (rel, tag) = row?;
                out.entry((source_id.to_string(), rel))
                    .or_default()
                    .push(tag);
            }
        }
    }
    Ok(out)
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;

    #[test]
    fn search_text_includes_name_folder_repo_and_tags() {
        let text = build_search_text(
            "海边.JPG",
            "旅行/2024",
            "素材盘",
            &["旅行".to_string(), "summer".to_string()],
        );
        assert!(text.contains("海边.jpg"));
        assert!(text.contains("旅行/2024"));
        assert!(text.contains("素材盘"));
        assert!(text.contains("summer"));
    }

    #[test]
    fn display_folder_prefixes_scan_root_relative_to_repo_root() {
        let source = ExternalSearchSource {
            source_id: "fes_x".into(),
            repo_id: "repo".into(),
            repo_name: "Vault".into(),
            kind: ExternalRepoKind::Obsidian,
            root: PathBuf::from("/vault/assets"),
            display_base: PathBuf::from("/vault"),
        };
        assert_eq!(display_folder(&source, "a/b.png"), "assets/a");
        assert_eq!(display_folder(&source, "c.png"), "assets");
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod perf_tests {
    use super::*;
    use std::time::Instant;

    fn perf_enabled() -> bool {
        std::env::var("FF_EXTERNAL_SEARCH_PERF").is_ok()
    }

    fn seed_source(conn: &Connection, n: usize, source_id: &str, kind: &str, repo_name: &str) {
        let tx = conn.unchecked_transaction().unwrap();
        tx.execute(
            "INSERT OR REPLACE INTO sources(source_id, repo_id, repo_name, kind, root, display_base, indexed_at)
             VALUES (?1, ?1, ?2, ?3, '/ext', '/ext', 1)",
            params![source_id, repo_name, kind],
        )
        .unwrap();
        let tags_pool = [
            "风景", "旅行", "人像", "美食", "街拍", "建筑", "插画", "设计", "参考", "素材",
            "灵感", "待整理", "截图", "壁纸", "ui", "ux", "design", "travel", "nature",
        ];
        let folders = ["旅行/2024", "旅行/2023", "设计/界面", "附件/日记", "下载/壁纸", ".assets/guides"];
        let prefixes = ["微信图片_2024", "IMG_", "DSC_", "银杏_", "海边_", "设计_"];
        let mut item = tx
            .prepare_cached(
                "INSERT INTO items(source_id, rel, name, title, ext, folder, mtime, bytes, search)
                 VALUES (?1, ?2, ?3, ?4, 'jpg', ?5, ?6, 1000, ?7)",
            )
            .unwrap();
        let mut tag_stmt = tx
            .prepare_cached("INSERT OR IGNORE INTO item_tags(source_id, rel, tag) VALUES (?1, ?2, ?3)")
            .unwrap();
        for i in 0..n {
            let name = format!(
                "{}{:06}.jpg",
                prefixes[(i * 7 + n) % prefixes.len()],
                i
            );
            let title = name.trim_end_matches(".jpg").to_string();
            let folder = folders[i % folders.len()];
            let mut tags: Vec<String> = Vec::new();
            let base = (i * 13 + 5) % tags_pool.len();
            let count = i % 5;
            for k in 0..count {
                let tag = tags_pool[(base + k * 3) % tags_pool.len()].to_string();
                if !tags.contains(&tag) {
                    tags.push(tag);
                }
            }
            // 保证 tag_and 查询有稳定命中样本。
            if i % 97 == 0 {
                for t in ["旅行", "待整理"] {
                    if !tags.iter().any(|x| x == t) {
                        tags.push(t.to_string());
                    }
                }
            }
            let rel = format!("{folder}/{name}");
            let search = format!("{name} {folder} {repo_name} {}", tags.join(" ")).to_lowercase();
            let mtime = 1_672_531_200_000i64 + i as i64 * 1000;
            item.execute(params![source_id, rel, name, title, folder, mtime, search]).unwrap();
            for tag in &tags {
                tag_stmt.execute(params![source_id, rel, tag]).unwrap();
            }
        }
        drop(item);
        drop(tag_stmt);
        tx.commit().unwrap();
    }

    fn measure(index: &ExternalSearchIndex, active: &[String], label: &str, query: ExternalSearchQuery) {
        let mut cold = Vec::new();
        let mut hot = Vec::new();
        for _ in 0..3 {
            let t0 = Instant::now();
            let page = index.search(&query, active, 60, 0).unwrap();
            cold.push((t0.elapsed().as_secs_f64() * 1000.0, page.total, page.hits.len()));
        }
        for _ in 0..5 {
            let t0 = Instant::now();
            let page = index.search(&query, active, 60, 0).unwrap();
            hot.push((t0.elapsed().as_secs_f64() * 1000.0, page.total, page.hits.len()));
        }
        let med = |v: &[f64]| {
            let mut s = v.to_vec();
            s.sort_by(|a, b| a.partial_cmp(b).unwrap());
            s[s.len() / 2]
        };
        println!(
            "  {label}: hits={} page={} cold_med={:.1}ms hot_med={:.1}ms",
            cold[0].1,
            cold[0].2,
            med(&cold.iter().map(|x| x.0).collect::<Vec<_>>()),
            med(&hot.iter().map(|x| x.0).collect::<Vec<_>>())
        );
    }

    #[test]
    #[ignore]
    fn external_search_perf_bench() {
        if !perf_enabled() {
            return;
        }
        let sizes: Vec<usize> = std::env::var("FF_EXTERNAL_SEARCH_PERF_SIZES")
            .ok()
            .and_then(|v| {
                let parsed: Vec<usize> = v.split(',').filter_map(|s| s.parse().ok()).collect();
                (!parsed.is_empty()).then_some(parsed)
            })
            .unwrap_or_else(|| vec![100_000, 300_000]);
        let base_dir = std::env::var("FF_EXTERNAL_SEARCH_PERF_DIR").ok();
        let temp_dir = if base_dir.is_none() { Some(tempfile::tempdir().unwrap()) } else { None };
        for n in sizes {
            let lib: &Path = match (&base_dir, &temp_dir) {
                (Some(dir), _) => {
                    let p = Path::new(dir).join(n.to_string());
                    std::fs::create_dir_all(&p).unwrap();
                    Box::leak(p.into_boxed_path())
                }
                (None, Some(dir)) => dir.path(),
                _ => unreachable!(),
            };
            let t0 = Instant::now();
            let index = ExternalSearchIndex::open(lib).unwrap();
            let existing: i64 = index.conn.query_row("SELECT COUNT(*) FROM items", [], |r| r.get(0)).unwrap();
            if existing == 0 {
                seed_source(&index.conn, n / 3, "src_folder", "folder", "本地素材盘");
                seed_source(&index.conn, n / 3, "src_quiet", "quiet", "Quiet 笔记库");
                seed_source(&index.conn, n - 2 * (n / 3), "src_obsidian", "obsidian", "Obsidian 知识库");
            }
            let build_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let active = vec![
                "src_folder".to_string(),
                "src_quiet".to_string(),
                "src_obsidian".to_string(),
            ];
            println!(
                "n={n} build={:.0}ms db={:.1}MB",
                build_ms,
                std::fs::metadata(search_index_path(lib))
                    .map(|m| m.len() as f64 / 1_048_576.0)
                    .unwrap_or(0.0)
            );
            measure(
                &index,
                &active,
                "filename_cjk2",
                ExternalSearchQuery { text: "银杏".into(), ..Default::default() },
            );
            measure(
                &index,
                &active,
                "filename_mixed",
                ExternalSearchQuery { text: "微信图片_2024".into(), ..Default::default() },
            );
            measure(
                &index,
                &active,
                "tag_and",
                ExternalSearchQuery { tags: vec!["旅行".into(), "待整理".into()], ..Default::default() },
            );
            measure(
                &index,
                &active,
                "folder",
                ExternalSearchQuery { text: "附件/日记".into(), ..Default::default() },
            );
            measure(
                &index,
                &active,
                "repo",
                ExternalSearchQuery { text: "Obsidian 知识库".into(), ..Default::default() },
            );
            measure(
                &index,
                &active,
                "noresult_cjk4",
                ExternalSearchQuery { text: "完全不存在的词".into(), ..Default::default() },
            );
            drop(index);
        }
    }
}
