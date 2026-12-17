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
            .filter_entry(keep_entry)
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

    /// 标签改写后增量更新单张图片的索引标签与搜索文本（未索引的图片静默忽略）。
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
        if let Some((name, folder, repo_name)) = row {
            for tag in &normalized {
                tx.execute(
                    "INSERT OR IGNORE INTO item_tags(source_id, rel, tag) VALUES (?1, ?2, ?3)",
                    params![source_id, rel, tag],
                )?;
            }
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
        for (source_id, rel, name, folder, repo_name) in pairs {
            tx.execute(
                "DELETE FROM item_tags WHERE source_id = ?1 AND rel = ?2 AND tag = ?3",
                params![source_id, rel, normalized],
            )?;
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

    /// 查询外部图片；只返回 `active_source_ids` 中仍挂载可读的来源。
    pub fn search(
        &self,
        query: &ExternalSearchQuery,
        active_source_ids: &[String],
        limit: usize,
        offset: usize,
    ) -> Result<ExternalSearchPage> {
        let mut active: Vec<String> = Vec::new();
        for id in active_source_ids {
            if !active.contains(id) {
                active.push(id.clone());
            }
        }
        if active.is_empty() {
            return Ok(ExternalSearchPage::default());
        }
        let mut where_parts: Vec<String> = Vec::new();
        let mut values: Vec<Value> = Vec::new();
        where_parts.push(format!(
            "i.source_id IN ({})",
            placeholders(active.len())
        ));
        values.extend(active.into_iter().map(Value::Text));

        if !query.kinds.is_empty() {
            let kinds: Vec<&'static str> = query
                .kinds
                .iter()
                .filter(|kind| **kind != ExternalRepoKind::ApplePhotos)
                .map(|kind| kind.as_str())
                .collect();
            if kinds.is_empty() {
                // 明确只选 Apple（不建索引）时结果必须为空，不能退化成不限来源。
                return Ok(ExternalSearchPage::default());
            }
            where_parts.push(format!("s.kind IN ({})", placeholders(kinds.len())));
            values.extend(kinds.into_iter().map(|kind| Value::Text(kind.to_string())));
        } else {
            where_parts.push("s.kind != 'apple-photos'".to_string());
        }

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

        for tag in normalize_tags(&query.tags) {
            where_parts.push(
                "EXISTS (SELECT 1 FROM item_tags t
                         WHERE t.source_id = i.source_id AND t.rel = i.rel AND t.tag = ?)"
                    .to_string(),
            );
            values.push(Value::Text(tag));
        }

        let where_sql = where_parts.join(" AND ");
        let count_sql = format!(
            "SELECT COUNT(*) FROM items i JOIN sources s ON s.source_id = i.source_id WHERE {where_sql}"
        );
        let total: i64 = self
            .conn
            .query_row(&count_sql, params_from_iter(values.iter()), |row| row.get(0))?;

        let limit = if limit == 0 { DEFAULT_PAGE_LIMIT } else { limit };
        let page_sql = format!(
            "SELECT i.source_id, i.rel, i.name, i.title, i.ext, i.folder, i.mtime, i.bytes,
                    i.width, i.height, s.repo_id, s.repo_name, s.kind, s.root
             FROM items i JOIN sources s ON s.source_id = i.source_id
             WHERE {where_sql}
             ORDER BY i.mtime DESC, i.rel ASC
             LIMIT ? OFFSET ?"
        );
        let mut page_values = values;
        page_values.push(Value::Integer(limit as i64));
        page_values.push(Value::Integer(offset as i64));
        let mut stmt = self.conn.prepare(&page_sql)?;
        let rows = stmt.query_map(params_from_iter(page_values.iter()), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, i64>(8)?,
                row.get::<_, i64>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, String>(11)?,
                row.get::<_, String>(12)?,
                row.get::<_, String>(13)?,
            ))
        })?;
        let raw = rows.collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);

        let mut tags_map = load_tags_for_hits(&self.conn, &raw)?;
        let hits = raw
            .into_iter()
            .map(|row| {
                let key = (row.0.clone(), row.1.clone());
                let tags = tags_map.remove(&key).unwrap_or_default();
                ExternalSearchHit {
                    source_id: row.0,
                    rel: row.1,
                    name: row.2,
                    title: row.3,
                    ext: row.4,
                    folder: row.5,
                    mtime_ms: row.6,
                    bytes: row.7 as u64,
                    width: row.8.max(0) as u32,
                    height: row.9.max(0) as u32,
                    repo_id: row.10,
                    repo_name: row.11,
                    kind: ExternalRepoKind::from_wire(&row.12),
                    root: PathBuf::from(row.13),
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
    raw: &[(String, String, String, String, String, String, i64, i64, i64, i64, String, String, String, String)],
) -> Result<HashMap<HitKey, Vec<String>>> {
    let mut out: HashMap<HitKey, Vec<String>> = HashMap::new();
    let mut by_source: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for row in raw {
        by_source.entry(row.0.as_str()).or_default().push(row.1.as_str());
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
