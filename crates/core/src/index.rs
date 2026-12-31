//! SQLite（FTS5）可重建索引。删掉 `index.db` 后由 `item.json` 全量重建。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params, params_from_iter, types::Value};
use walkdir::WalkDir;

use crate::api::{
    BodyHit, CoreError, Counts, Filter, FolderId, ItemId, ItemKind, ItemSummary, Page, Result,
    ScopeFilter, SearchGroups, Sort, TagCount,
};
use crate::article;
use crate::clip_images::{ArticleImageSlot, article_image_slots};
use crate::model::{ItemJson, LibraryJson, MAX_ITEM_SCHEMA_VERSION, read_item_json};
use crate::color::{self, classify_hex};
use crate::translate::{TranslationKey, TranslationRecord};
use crate::util::{item_dir, normalize_tags, now_ms, rfc3339_to_ms};

const SCHEMA_VERSION: &str = "14";
const MAX_TRANSLATION_ROWS: i64 = 20_000;
const MAX_TRANSLATION_BYTES: i64 = 64 * 1024 * 1024;

/// 一条扫描结果：条目与是否位于回收站。
pub(crate) struct ScannedItem {
    pub item: ItemJson,
    pub dir: std::path::PathBuf,
    pub trashed: bool,
    pub article_text: Option<String>,
    pub clip_slots: Vec<ArticleImageSlot>,
}

/// 扫描结果。
pub(crate) struct ScanOutcome {
    pub items: Vec<ScannedItem>,
    pub failed: usize,
    files: Vec<ItemSchemaFile>,
}

struct ItemSchemaFile {
    path: String,
    item_id: String,
    stamp: String,
}

/// 索引连接。
pub(crate) struct Index {
    conn: Connection,
    root: Option<PathBuf>,
}

/// 索引里定位条目所需的少量字段。
pub(crate) struct IndexedRow {
    pub added_at: i64,
    pub deleted_at: Option<i64>,
    pub sha256: String,
}

/// 派生索引里一页剪藏配图行（JOIN 活跃文章元数据）。
pub(crate) struct ClipImageRow {
    pub article_id: String,
    pub dest: String,
    pub slot_index: u32,
    pub slot_total: u32,
    pub width: u32,
    pub height: u32,
    pub article_title: String,
    pub author: Option<String>,
    pub source_url: Option<String>,
    pub added_at: i64,
    pub published_at: Option<String>,
}

impl Index {
    /// 使用可读且当前的磁盘索引。需要重建时，调用方改用内存索引。
    pub(crate) fn open_current_read_only(path: &Path, root: &Path) -> Result<Option<Self>> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        let version: Option<String> = conn.query_row(
            "SELECT value FROM meta WHERE key='schema_version'",
            [],
            |row| row.get(0),
        ).optional()?;
        let index = Self { conn, root: None };
        if version.as_deref() == Some(SCHEMA_VERSION)
            && !index.is_dirty()?
            && index.item_schema_is_verified(root)?
        {
            Ok(Some(index))
        } else {
            Ok(None)
        }
    }

    pub(crate) fn in_memory() -> Result<Self> {
        let mut index = Self { conn: Connection::open_in_memory()?, root: None };
        index.init_schema()?;
        Ok(index)
    }

    /// 打开（必要时创建）索引库。
    pub(crate) fn open(path: &Path, root: &Path) -> Result<(Self, bool)> {
        let existed = path.exists();
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        // 一万条库的索引不大，给足页缓存并 mmap，避免冷启动反复读盘。
        conn.execute_batch(
            "PRAGMA cache_size=-65536;
             PRAGMA mmap_size=268435456;
             PRAGMA temp_store=MEMORY;",
        )?;
        let mut index = Self { conn, root: Some(root.to_path_buf()) };
        index.init_schema()?;
        Ok((index, existed))
    }

    fn init_schema(&mut self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS item_schema_files (
                path TEXT PRIMARY KEY,
                item_id TEXT NOT NULL,
                stamp TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_item_schema_files_id ON item_schema_files(item_id);
            CREATE TABLE IF NOT EXISTS items (
                rowid INTEGER PRIMARY KEY,
                id TEXT NOT NULL UNIQUE,
                title TEXT NOT NULL,
                note TEXT NOT NULL DEFAULT '',
                ext TEXT NOT NULL,
                width INTEGER NOT NULL,
                height INTEGER NOT NULL,
                bytes INTEGER NOT NULL,
                added_at INTEGER NOT NULL,
                favorite INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT 'filed',
                kind TEXT NOT NULL DEFAULT 'image',
                deleted_at INTEGER,
                sha256 TEXT NOT NULL,
                original_filename TEXT NOT NULL,
                source_path TEXT,
                source_url TEXT,
                source_url_norm TEXT NOT NULL DEFAULT '',
                author TEXT,
                published_at TEXT,
                excerpt TEXT,
                reading_min INTEGER NOT NULL DEFAULT 0,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                expected_bytes INTEGER NOT NULL DEFAULT 0,
                read INTEGER NOT NULL DEFAULT 0,
                highlight_count INTEGER NOT NULL DEFAULT 0,
                has_cover INTEGER NOT NULL DEFAULT 0,
                platform TEXT,
                video_file TEXT,
                site_icon TEXT,
                quiet_path TEXT NOT NULL DEFAULT '',
                palette TEXT NOT NULL DEFAULT '',
                palette_version INTEGER NOT NULL DEFAULT 0,
                search TEXT NOT NULL DEFAULT '',
                article_text TEXT NOT NULL DEFAULT '',
                rating INTEGER NOT NULL DEFAULT 0,
                is_live_photo INTEGER NOT NULL DEFAULT 0,
                live_photo_video TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_items_added ON items(added_at);
            CREATE INDEX IF NOT EXISTS idx_items_sha ON items(sha256);
            CREATE INDEX IF NOT EXISTS idx_items_deleted ON items(deleted_at);
            CREATE INDEX IF NOT EXISTS idx_items_title ON items(title COLLATE NOCASE);
            CREATE INDEX IF NOT EXISTS idx_items_bytes ON items(bytes);
            CREATE INDEX IF NOT EXISTS idx_items_source_path ON items(source_path) WHERE deleted_at IS NULL AND source_path IS NOT NULL;
            CREATE TABLE IF NOT EXISTS item_tags (
                item_id TEXT NOT NULL,
                tag TEXT NOT NULL,
                PRIMARY KEY (item_id, tag)
            );
            CREATE INDEX IF NOT EXISTS idx_tags_tag ON item_tags(tag);
            CREATE TABLE IF NOT EXISTS item_folders (
                item_id TEXT NOT NULL,
                folder_id TEXT NOT NULL,
                PRIMARY KEY (item_id, folder_id)
            );
            CREATE INDEX IF NOT EXISTS idx_item_folders_folder ON item_folders(folder_id);
            -- 条目色板派生表（可删重建）：kind 1 有彩色 / 0 无彩色；有彩色按 family
            -- 色系匹配，无彩色按 OKLab 明度 l（×1000）容差匹配。
            CREATE TABLE IF NOT EXISTS item_colors (
                item_id TEXT NOT NULL,
                r INTEGER NOT NULL,
                g INTEGER NOT NULL,
                b INTEGER NOT NULL,
                kind INTEGER NOT NULL DEFAULT 1,
                family INTEGER NOT NULL DEFAULT 0,
                l INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_colors_item ON item_colors(item_id);
            CREATE VIRTUAL TABLE IF NOT EXISTS items_fts USING fts5(
                id UNINDEXED,
                search,
                tokenize='trigram'
            );
            -- 正文副表：只收文章纯文本，供全局搜索的摘要与相关度排序。
            -- 与老表互不影响；旧库升级后由后台批回填，续跑进度靠游标 + 自身内容判定。
            CREATE VIRTUAL TABLE IF NOT EXISTS items_fts_body USING fts5(
                id UNINDEXED,
                body,
                tokenize='trigram'
            );
            -- 正文副表的 rowid 映射：按 id 删除/替换时避免 FTS5 全表扫描。
            CREATE TABLE IF NOT EXISTS body_rows (
                item_id TEXT PRIMARY KEY,
                fts_rowid INTEGER NOT NULL
            );
            -- 图库图片出处（派生索引，可随索引删除重建）：来源为 item.json 的 sources。
            CREATE TABLE IF NOT EXISTS item_sources (
                gallery_item_id TEXT NOT NULL,
                library_id TEXT NOT NULL,
                article_id TEXT NOT NULL,
                dest TEXT NOT NULL,
                PRIMARY KEY (gallery_item_id, library_id, article_id, dest)
            );
            CREATE INDEX IF NOT EXISTS idx_item_sources_article
                ON item_sources(library_id, article_id, dest);
            -- 剪藏正文配图目录的派生槽位（可随索引删除重建）：只存文章内位置与尺寸，
            -- 标题/作者/链接实时 JOIN items，避免每次打开目录重读文章 JSON/Markdown。
            CREATE TABLE IF NOT EXISTS clip_image_rows (
                article_id TEXT NOT NULL,
                dest TEXT NOT NULL,
                slot_index INTEGER NOT NULL,
                slot_total INTEGER NOT NULL,
                width INTEGER NOT NULL DEFAULT 0,
                height INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (article_id, dest)
            );
            CREATE INDEX IF NOT EXISTS idx_clip_image_rows_article
                ON clip_image_rows(article_id);
            -- 已写入配图派生槽位的文章；unreadable=1 表示读取失败，避免后台无限重试。
            CREATE TABLE IF NOT EXISTS clip_article_cache (
                article_id TEXT PRIMARY KEY,
                unreadable INTEGER NOT NULL DEFAULT 0
            );
            -- 本地译文缓存（独立表，与原文彻底分离）：按 (clip_id, content_hash,
            -- target_lang, engine_key) 持久化块/标题译文；老库打开时自动补建，零破坏存量数据。
            CREATE TABLE IF NOT EXISTS translations (
                clip_id TEXT NOT NULL,
                content_hash TEXT NOT NULL,
                target_lang TEXT NOT NULL,
                engine_key TEXT NOT NULL,
                item_kind TEXT NOT NULL,
                item_id TEXT NOT NULL,
                source_hash TEXT NOT NULL,
                source_text TEXT NOT NULL,
                translated_text TEXT NOT NULL,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (clip_id, content_hash, target_lang, engine_key, item_kind, item_id)
            );
            CREATE INDEX IF NOT EXISTS idx_translations_clip
                ON translations(clip_id, target_lang, item_kind);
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
        match version {
            Some(version)
                if version == SCHEMA_VERSION
                    && self.items_have_current_columns()?
                    && self.item_colors_have_current_columns()? => {}
            Some(_version) => {
                // 索引不是真相源，版本不符直接丢弃重建。
                self.conn.execute_batch(
                    "DROP TABLE IF EXISTS clip_article_cache;
                     DROP TABLE IF EXISTS clip_image_rows;
                     DROP TABLE IF EXISTS item_sources;
                     DROP TABLE IF EXISTS body_rows;
                     DROP TABLE IF EXISTS items_fts_body;
                     DROP TABLE IF EXISTS items_fts;
                     DROP TABLE IF EXISTS item_colors;
                     DROP TABLE IF EXISTS item_folders;
                     DROP TABLE IF EXISTS item_tags;
                     DROP TABLE IF EXISTS items;
                     DELETE FROM meta;",
                )?;
                self.init_schema()?;
                return Ok(());
            }
            None => {
                // meta 丢失但旧 items 表还在时，先丢掉旧表再建，避免缺 kind/article_text。
                if !self.items_have_current_columns()?
                    || !self.item_colors_have_current_columns()?
                {
                    self.conn.execute_batch(
                        "DROP TABLE IF EXISTS clip_article_cache;
                         DROP TABLE IF EXISTS clip_image_rows;
                         DROP TABLE IF EXISTS item_sources;
                         DROP TABLE IF EXISTS body_rows;
                         DROP TABLE IF EXISTS items_fts_body;
                         DROP TABLE IF EXISTS items_fts;
                         DROP TABLE IF EXISTS item_colors;
                         DROP TABLE IF EXISTS item_folders;
                         DROP TABLE IF EXISTS item_tags;
                         DROP TABLE IF EXISTS items;
                         DELETE FROM meta;",
                    )?;
                    self.init_schema()?;
                    return Ok(());
                }
                self.conn.execute(
                    "INSERT OR REPLACE INTO meta(key, value) VALUES('schema_version', ?1)",
                    params![SCHEMA_VERSION],
                )?;
                self.set_dirty(true)?;
            }
        }
        // 放在版本检查之后：旧库的 items 还没有新列，先重建再加索引。
        self.conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_items_status ON items(status);
             CREATE INDEX IF NOT EXISTS idx_items_kind ON items(kind);
             CREATE INDEX IF NOT EXISTS idx_items_read ON items(read);
             CREATE INDEX IF NOT EXISTS idx_items_hl ON items(highlight_count);
             CREATE INDEX IF NOT EXISTS idx_items_source_norm ON items(source_url_norm);
             CREATE INDEX IF NOT EXISTS idx_items_article_key
                 ON items(kind, source_url_norm, sha256);
             CREATE INDEX IF NOT EXISTS idx_colors_match ON item_colors(kind, family, l);",
        )?;
        Ok(())
    }

    /// 译文缓存表是否存在（只读打开旧库时可能尚未补建）。
    fn has_translations_table(&self) -> Result<bool> {
        let exists: Option<String> = self
            .conn
            .query_row(
                "SELECT name FROM sqlite_master WHERE type='table' AND name='translations'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(exists.is_some())
    }

    /// 读取某缓存键下全部译文记录。
    ///
    /// 只返回当前切块/提示词 schema 版本写入的记录；旧版本缓存保留了文件与行本身，
    /// 仅因 `source_hash` 前缀不匹配而不被误用（之后按新块正常重译）。
    pub(crate) fn translations_load(&self, key: &TranslationKey) -> Result<Vec<TranslationRecord>> {
        if !self.has_translations_table()? {
            return Ok(Vec::new());
        }
        let prefix = format!("{}%", crate::translate::current_source_hash_prefix());
        let mut stmt = self.conn.prepare(
            "SELECT item_kind, item_id, source_hash, source_text, translated_text
             FROM translations
             WHERE clip_id=?1 AND content_hash=?2 AND target_lang=?3 AND engine_key=?4
               AND source_hash LIKE ?5",
        )?;
        let rows = stmt.query_map(
            params![key.clip_id, key.content_hash, key.target_lang, key.engine_key, prefix],
            |row| {
                Ok(TranslationRecord {
                    item_kind: row.get(0)?,
                    item_id: row.get(1)?,
                    source_hash: row.get(2)?,
                    source_text: row.get(3)?,
                    translated_text: row.get(4)?,
                })
            },
        )?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// 按主键 upsert 写入译文记录。
    pub(crate) fn translations_save(
        &self,
        key: &TranslationKey,
        rows: &[TranslationRecord],
    ) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        if !self.has_translations_table()? {
            // 只读打开旧库不会走到这里（写入口会先 ensure_writable），防御性返回。
            return Ok(());
        }
        let now = now_ms();
        let mut stmt = self.conn.prepare(
            "INSERT INTO translations
                (clip_id, content_hash, target_lang, engine_key, item_kind, item_id,
                 source_hash, source_text, translated_text, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(clip_id, content_hash, target_lang, engine_key, item_kind, item_id)
             DO UPDATE SET
                source_hash=excluded.source_hash,
                source_text=excluded.source_text,
                translated_text=excluded.translated_text,
                updated_at=excluded.updated_at",
        )?;
        for row in rows {
            stmt.execute(params![
                key.clip_id,
                key.content_hash,
                key.target_lang,
                key.engine_key,
                row.item_kind,
                row.item_id,
                row.source_hash,
                row.source_text,
                row.translated_text,
                now
            ])?;
        }
        drop(stmt);
        self.prune_translations()?;
        Ok(())
    }

    /// 译文缓存裁剪：按条数与字节上限淘汰最久未更新的记录，避免缓存无限膨胀。
    pub(crate) fn prune_translations(&self) -> Result<()> {
        self.prune_translations_to(MAX_TRANSLATION_ROWS, MAX_TRANSLATION_BYTES)
    }

    fn prune_translations_to(&self, max_rows: i64, max_bytes: i64) -> Result<()> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM translations", [], |row| row.get(0))?;
        if count > max_rows {
            self.conn.execute(
                "DELETE FROM translations WHERE rowid IN (
                    SELECT rowid FROM translations
                    ORDER BY updated_at ASC, rowid ASC
                    LIMIT ?1
                 )",
                params![count - max_rows],
            )?;
        }
        loop {
            let (rows, usage): (i64, i64) = self.conn.query_row(
                "SELECT COUNT(*), COALESCE(SUM(LENGTH(CAST(source_text AS BLOB)) + LENGTH(CAST(translated_text AS BLOB))), 0)
                 FROM translations",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            if usage <= max_bytes || rows == 0 {
                break;
            }
            let avg = (usage / rows).max(1);
            let excess = usage - max_bytes;
            let batch = ((excess + avg - 1) / avg).clamp(1, 256);
            let deleted = self.conn.execute(
                "DELETE FROM translations WHERE rowid IN (
                    SELECT rowid FROM translations
                    ORDER BY updated_at ASC, rowid ASC
                    LIMIT ?1
                 )",
                params![batch],
            )?;
            if deleted == 0 {
                break;
            }
        }
        Ok(())
    }

    /// 导出用：某文章在目标语言下的全部块译文（跨引擎取最新一条）。
    pub(crate) fn translations_for_export(
        &self,
        clip_id: &str,
        content_hash: &str,
        target_lang: &str,
    ) -> Result<HashMap<String, String>> {
        if !self.has_translations_table()? {
            return Ok(HashMap::new());
        }
        let prefix = format!("{}%", crate::translate::current_source_hash_prefix());
        let mut stmt = self.conn.prepare(
            "SELECT item_id, translated_text FROM translations
             WHERE clip_id=?1 AND content_hash=?2 AND target_lang=?3 AND item_kind='block'
               AND source_hash LIKE ?4
             ORDER BY updated_at DESC, item_id ASC",
        )?;
        let rows = stmt.query_map(params![clip_id, content_hash, target_lang, prefix], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (item_id, text) = row?;
            out.entry(item_id).or_insert(text);
        }
        Ok(out)
    }

    /// 全部剪藏的已缓存译题：限定当前引擎，并要求标题与最新块译文属于同一 content_hash，
    /// 避免正文已更新后继续展示旧 hash 的译题。
    pub(crate) fn translation_titles(
        &self,
        target_lang: &str,
        engine_key: &str,
    ) -> Result<HashMap<String, String>> {
        if !self.has_translations_table()? {
            return Ok(HashMap::new());
        }
        let prefix = format!("{}%", crate::translate::current_source_hash_prefix());
        let mut stmt = self.conn.prepare(
            "SELECT t.clip_id, t.translated_text FROM translations t
             WHERE t.target_lang=?1 AND t.engine_key=?2 AND t.item_kind='title'
               AND t.source_hash LIKE ?3
               AND t.content_hash = COALESCE((
                   SELECT b.content_hash FROM translations b
                   WHERE b.clip_id=t.clip_id AND b.target_lang=t.target_lang
                     AND b.engine_key=t.engine_key AND b.item_kind='block'
                     AND b.source_hash LIKE ?3
                   ORDER BY b.updated_at DESC, b.rowid DESC LIMIT 1
               ), t.content_hash)
             ORDER BY t.updated_at DESC, t.clip_id ASC",
        )?;
        let rows = stmt.query_map(params![target_lang, engine_key, prefix], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (clip_id, title) = row?;
            out.entry(clip_id).or_insert(title);
        }
        Ok(out)
    }

    /// 译文缓存占用字节（粗略按原文 + 译文 UTF-8 长度）。
    pub(crate) fn translations_usage(&self) -> Result<u64> {
        if !self.has_translations_table()? {
            return Ok(0);
        }
        let total: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(LENGTH(CAST(source_text AS BLOB)) + LENGTH(CAST(translated_text AS BLOB))), 0)
             FROM translations",
            [],
            |row| row.get(0),
        )?;
        Ok(total.max(0) as u64)
    }

    /// 清空译文缓存表并返回释放字节数（只删译文表，绝不触碰图库条目/原文件）。
    pub(crate) fn translations_clear(&self) -> Result<u64> {
        if !self.has_translations_table()? {
            return Ok(0);
        }
        let freed = self.translations_usage()?;
        self.conn.execute("DELETE FROM translations", [])?;
        Ok(freed)
    }

    fn items_have_current_columns(&self) -> Result<bool> {
        let mut stmt = self.conn.prepare("PRAGMA table_info(items)")?;
        let mut has_kind = false;
        let mut has_article_text = false;
        let mut has_read = false;
        let mut has_hl = false;
        let mut has_cover = false;
        let mut has_site_icon = false;
        let mut has_duration = false;
        let mut has_expected_bytes = false;
        let mut has_platform = false;
        let mut has_video_file = false;
        let mut has_quiet_path = false;
        let mut has_rating = false;
        let mut has_published_at = false;
        let mut has_palette_version = false;
        let mut has_live_photo = false;
        let mut has_live_photo_video = false;
        let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
        for name in rows {
            match name?.as_str() {
                "kind" => has_kind = true,
                "article_text" => has_article_text = true,
                "read" => has_read = true,
                "highlight_count" => has_hl = true,
                "has_cover" => has_cover = true,
                "site_icon" => has_site_icon = true,
                "duration_ms" => has_duration = true,
                "expected_bytes" => has_expected_bytes = true,
                "platform" => has_platform = true,
                "video_file" => has_video_file = true,
                "quiet_path" => has_quiet_path = true,
                "rating" => has_rating = true,
                "published_at" => has_published_at = true,
                "palette_version" => has_palette_version = true,
                "is_live_photo" => has_live_photo = true,
                "live_photo_video" => has_live_photo_video = true,
                _ => {}
            }
        }
        Ok(has_kind
            && has_article_text
            && has_read
            && has_hl
            && has_cover
            && has_site_icon
            && has_duration
            && has_expected_bytes
            && has_platform
            && has_video_file
            && has_quiet_path
            && has_rating
            && has_published_at
            && has_palette_version
            && has_live_photo
            && has_live_photo_video)
    }

    fn item_colors_have_current_columns(&self) -> Result<bool> {
        let mut stmt = self.conn.prepare("PRAGMA table_info(item_colors)")?;
        let mut has_kind = false;
        let mut has_family = false;
        let mut has_l = false;
        let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
        for name in rows {
            match name?.as_str() {
                "kind" => has_kind = true,
                "family" => has_family = true,
                "l" => has_l = true,
                _ => {}
            }
        }
        Ok(has_kind && has_family && has_l)
    }

    /// 索引是否处于「重建中」状态。
    pub(crate) fn is_dirty(&self) -> Result<bool> {
        let value: Option<String> = self
            .conn
            .query_row("SELECT value FROM meta WHERE key='dirty'", [], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(value.as_deref() == Some("1"))
    }

    /// 设置重建中标记。
    pub(crate) fn set_dirty(&self, dirty: bool) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('dirty', ?1)",
            params![if dirty { "1" } else { "0" }],
        )?;
        Ok(())
    }

    fn meta_value(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row(
            "SELECT value FROM meta WHERE key=?1",
            [key],
            |row| row.get(0),
        ).optional()?)
    }

    pub(crate) fn ensure_item_schema_supported(&self) -> Result<()> {
        let Some(version) = self.meta_value("max_item_schema_version")? else {
            return Ok(());
        };
        let version = version.parse::<u64>().map_err(|error| {
            CoreError::Corrupt(format!("索引条目 schema 标记无效：{error}"))
        })?;
        if version > u64::from(MAX_ITEM_SCHEMA_VERSION) {
            return Err(CoreError::Unsupported(format!(
                "资料库条目 schema_version={version}，当前最高支持 {MAX_ITEM_SCHEMA_VERSION}"
            )));
        }
        Ok(())
    }

    pub(crate) fn item_schema_is_verified(&self, root: &Path) -> Result<bool> {
        let version = self.meta_value("max_item_schema_version")?
            .and_then(|value| value.parse::<u64>().ok());
        // 派生标记异常时回到真相源校验，兼容已恢复或已移除未来条目的图库。
        if !version.is_some_and(|version| version <= u64::from(MAX_ITEM_SCHEMA_VERSION))
            || self.meta_value("item_schema_scan_incomplete")?.as_deref() != Some("0")
            || self.meta_value("public_projection_rev")?.as_deref() != Some("1")
        {
            return Ok(false);
        }
        let has_stamps: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='item_schema_files')",
            [],
            |row| row.get(0),
        )?;
        if !has_stamps {
            return Ok(false);
        }
        let mut stmt = self.conn.prepare("SELECT path, stamp FROM item_schema_files")?;
        let mut saved = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<HashMap<String, String>>>()?;
        for (dir, _) in item_directories(root) {
            match item_schema_file(root, &dir) {
                Ok(Some(file)) if saved.remove(&file.path).as_deref() == Some(file.stamp.as_str()) => {}
                Ok(None) => {}
                _ => return Ok(false),
            }
        }
        Ok(saved.is_empty())
    }

    fn remember_item_schema(&self, conn: &Connection, item: &ItemJson, trashed: bool) -> Result<()> {
        conn.execute(
            "UPDATE meta SET value=?1 WHERE key='max_item_schema_version'
             AND CAST(value AS INTEGER) < ?1",
            params![item.schema_version],
        )?;
        let Some(root) = &self.root else { return Ok(()) };
        let added_at = rfc3339_to_ms(&item.added_at)
            .ok_or_else(|| CoreError::Corrupt(format!("条目 {} 的 added_at 无效", item.id)))?;
        let canonical = item_dir(root, added_at, &item.id);
        let trash = crate::meta_dir(root).join("trash").join(&item.id);
        let file = if trashed {
            item_schema_file(root, &trash).ok().flatten()
                .or_else(|| item_schema_file(root, &canonical).ok().flatten())
        } else {
            item_schema_file(root, &canonical).ok().flatten()
        };
        if let Some(file) = file {
            conn.execute("DELETE FROM item_schema_files WHERE item_id=?1 AND path<>?2", params![item.id, file.path])?;
            record_item_schema_file(conn, &file)?;
        } else {
            conn.execute("DELETE FROM item_schema_files WHERE item_id=?1", [&item.id])?;
        }
        Ok(())
    }

    /// 全量重建；`progress` 每写入一条调用一次，返回写入失败的条数。
    ///
    /// 打开图库时保留已经建立的正文索引。主动重扫可让后台重新分批回填。
    pub(crate) fn rebuild(
        &mut self,
        scanned: &ScanOutcome,
        preserve_body: bool,
        progress: &mut dyn FnMut(usize, usize, &str),
    ) -> Result<usize> {
        let body_done = preserve_body && self.meta_value("body_backfill_done")?.as_deref() == Some("1");
        self.set_dirty(true)?;
        let tx = self.conn.transaction()?;
        let mut covered = HashSet::new();
        if preserve_body && !body_done {
            let mut stmt = tx.prepare("SELECT item_id FROM body_rows")?;
            covered = stmt.query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<_>>()?;
        }
        tx.execute_batch(
            "DELETE FROM clip_article_cache;
             DELETE FROM clip_image_rows;
             DELETE FROM item_sources;
             DELETE FROM body_rows;
             DELETE FROM items_fts_body;
             DELETE FROM items_fts;
             DELETE FROM item_colors;
             DELETE FROM item_folders;
             DELETE FROM item_tags;
             DELETE FROM items;
             DELETE FROM item_schema_files;",
        )?;
        let mut failed = 0usize;
        {
            let mut insert = ItemInserter::new(&tx);
            for (index, entry) in scanned.items.iter().enumerate() {
                let text = entry.article_text.as_deref().unwrap_or("");
                let indexed_text = (body_done || covered.contains(&entry.item.id)).then_some(text);
                if insert
                    .insert(&entry.item, entry.trashed, text, indexed_text)
                    .is_ok()
                {
                    if entry.item.kind == ItemKind::Article
                        && replace_clip_rows_conn(&tx, &entry.item.id, &entry.clip_slots)
                            .is_err()
                    {
                        failed += 1;
                    }
                } else {
                    // 单条坏数据不阻断重建，计入失败数。
                    failed += 1;
                }
                progress(index + 1, scanned.items.len(), &entry.item.title);
            }
        }
        // 条目读失败只留下兼容校验待重试信号，已建立的索引仍可使用。
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('item_schema_scan_incomplete', ?1)",
            params![if scanned.failed > 0 { "1" } else { "0" }],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('dirty', ?1)",
            params![if failed > 0 { "1" } else { "0" }],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('body_backfill_done', ?1)",
            params![if body_done { "1" } else { "0" }],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('body_backfill_cursor',
                CASE WHEN ?1 THEN (SELECT COALESCE(MAX(rowid), 0) FROM items) ELSE 0 END)",
            params![body_done],
        )?;
        let version = scanned.items.iter().map(|entry| entry.item.schema_version).max().unwrap_or(0);
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('max_item_schema_version', ?1)",
            params![version],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('public_projection_rev', '1')",
            [],
        )?;
        for file in &scanned.files {
            record_item_schema_file(&tx, file)?;
        }
        tx.commit()?;
        Ok(failed)
    }

    /// 回收站里的条目 ID。
    pub(crate) fn trash_snapshot(&self) -> Result<crate::api::TrashSnapshot> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, deleted_at FROM items WHERE deleted_at IS NOT NULL"
        )?;
        let rows = stmt.query_map([], |row| {
            let kind: String = row.get(1)?;
            Ok((row.get(0)?, (ItemKind::from_json(Some(&kind)), row.get(2)?)))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// 旧版 Apple 照片来源条目候选（仅活跃、来源前缀精确为 apple-photo://）。
    pub(crate) fn live_photo_candidates(&self) -> Result<Vec<crate::live_photo::LiveCandidate>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, added_at, kind, source_path, is_live_photo, live_photo_video
             FROM items
             WHERE deleted_at IS NULL AND source_path LIKE 'apple-photo://%'
             ORDER BY added_at ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)? != 0,
                row.get::<_, Option<String>>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, added_at, kind, source_path, indexed_live_photo, indexed_live_video) = row?;
            out.push(crate::live_photo::LiveCandidate {
                id,
                added_at,
                kind: ItemKind::from_json(kind.as_deref()),
                source_path,
                indexed_live_photo,
                indexed_live_video,
            });
        }
        Ok(out)
    }

    /// 按 sha256 找已有条目（含回收站）。
    pub(crate) fn find_by_sha(&self, sha256: &str) -> Result<Option<ItemId>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM items WHERE sha256 = ?1 LIMIT 1",
                params![sha256],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// 当前未删除的图片/视频条目内容 SHA-256 集合（迁移预检去重预估用，只读）。
    pub(crate) fn active_sha256_set(&self) -> Result<std::collections::BTreeSet<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT sha256 FROM items
             WHERE deleted_at IS NULL AND kind IN ('image', 'video')",
        )?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = std::collections::BTreeSet::new();
        for row in rows {
            out.insert(row?);
        }
        Ok(out)
    }

    /// 按原图字节 SHA-256 列出图库图片候选（只匹配 `kind='image'`，优先未删除，其次回收站）。
    ///
    /// 返回 `(条目 ID, 是否在回收站)`；文章条目的 `sha256` 是 Markdown 哈希，绝不能混用。
    /// 调用方须再核验候选原件的真实内容，不能只凭索引里的哈希字符串认定同一张图。
    pub(crate) fn find_images_by_sha(&self, sha256: &str) -> Result<Vec<(ItemId, bool)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, deleted_at IS NOT NULL FROM items
             WHERE kind = 'image' AND sha256 = ?1
             ORDER BY (deleted_at IS NOT NULL) ASC, added_at DESC",
        )?;
        let rows = stmt.query_map(params![sha256], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? != 0))
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// 图库图片出处索引：`(article_id, dest) -> (gallery_item_id, trashed)`。
    ///
    /// 同一来源被多条图库图片引用时优先未删除的条目；库 ID 不匹配的引用不参与。
    pub(crate) fn gallery_source_map(
        &self,
        library_id: &str,
    ) -> Result<HashMap<(String, String), (ItemId, bool)>> {
        let mut stmt = self.conn.prepare(
            "SELECT s.article_id, s.dest, s.gallery_item_id, g.deleted_at IS NOT NULL
             FROM item_sources s
             JOIN items g ON g.id = s.gallery_item_id
             WHERE s.library_id = ?1
             ORDER BY (g.deleted_at IS NOT NULL) ASC, s.gallery_item_id DESC",
        )?;
        let rows = stmt.query_map(params![library_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)? != 0,
            ))
        })?;
        let mut map = HashMap::new();
        for row in rows {
            let (article_id, dest, gallery_id, trashed) = row?;
            map.entry((article_id, dest)).or_insert((gallery_id, trashed));
        }
        Ok(map)
    }

    /// 旧版无出处图库图片的候选键：`(source_url_norm, 原文件名小写)`。
    ///
    /// 只用于在目录里提示「未确认」：旧条目和当前文章可能只是来源网址与文件名相同，
    /// 内容未必一致，不能据此认定已入库；显式加入时再由真实原件 SHA 去重并补出处。
    pub(crate) fn legacy_gallery_candidate_keys(
        &self,
    ) -> Result<HashSet<(String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT source_url_norm, original_filename
             FROM items
             WHERE kind = 'image' AND source_url_norm != ''
               AND NOT EXISTS (
                   SELECT 1 FROM item_sources s WHERE s.gallery_item_id = items.id
               )",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut keys = HashSet::new();
        for row in rows {
            let (url_norm, filename) = row?;
            keys.insert((url_norm, filename.to_lowercase()));
        }
        Ok(keys)
    }

    /// 重写某篇文章的派生配图槽位并标记已缓存（事务内完成）。
    pub(crate) fn replace_clip_article_rows(
        &self,
        article_id: &str,
        slots: &[ArticleImageSlot],
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        replace_clip_rows_conn(&tx, article_id, slots)?;
        tx.commit()?;
        Ok(())
    }

    /// 单测用：清空全部配图派生缓存，模拟旧库首次进入目录需增量回填。
    #[cfg(test)]
    pub(crate) fn clear_clip_cache_for_tests(&self) -> Result<()> {
        self.conn.execute_batch(
            "DELETE FROM clip_image_rows;
             DELETE FROM clip_article_cache;",
        )?;
        Ok(())
    }

    /// 文章读取失败：清空槽位并标记不可读，避免后台增量加载反复重试。
    pub(crate) fn mark_clip_article_unreadable(&self, article_id: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM clip_image_rows WHERE article_id=?1",
            params![article_id],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO clip_article_cache(article_id, unreadable) VALUES(?1, 1)",
            params![article_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// 尚未写入配图派生缓存活跃文章：`(id, added_at)`，按目录展示顺序取前 `limit` 篇。
    pub(crate) fn active_articles_missing_clip_cache(
        &self,
        limit: usize,
    ) -> Result<Vec<(ItemId, i64)>> {
        let limit = limit.max(1) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT i.id, i.added_at FROM items i
             WHERE i.kind = 'article' AND i.deleted_at IS NULL
               AND NOT EXISTS (
                   SELECT 1 FROM clip_article_cache c WHERE c.article_id = i.id
               )
             ORDER BY i.added_at DESC, i.id ASC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// 读取失败且仍需重试的活跃文章：`(id, added_at)`，按目录展示顺序从游标之后取前 `limit` 篇。
    ///
    /// 游标采用键集分页 `(added_at DESC, id ASC)`，避免固定取队首导致永久失败项饿死后续；
    /// 调用方负责在轮转结束/刷新/切库时清空游标。
    pub(crate) fn clip_unreadable_articles_after(
        &self,
        limit: usize,
        after: Option<&(i64, String)>,
    ) -> Result<Vec<(ItemId, i64)>> {
        let limit = limit.max(1) as i64;
        if let Some((added_at, id)) = after {
            let mut stmt = self.conn.prepare(
                "SELECT i.id, i.added_at FROM clip_article_cache c
                 JOIN items i ON i.id = c.article_id
                 WHERE c.unreadable != 0 AND i.kind = 'article' AND i.deleted_at IS NULL
                   AND (i.added_at < ?2 OR (i.added_at = ?2 AND i.id > ?3))
                 ORDER BY i.added_at DESC, i.id ASC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit, added_at, id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
            return Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?);
        }
        let mut stmt = self.conn.prepare(
            "SELECT i.id, i.added_at FROM clip_article_cache c
             JOIN items i ON i.id = c.article_id
             WHERE c.unreadable != 0 AND i.kind = 'article' AND i.deleted_at IS NULL
             ORDER BY i.added_at DESC, i.id ASC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// 文章当前是否仍为活跃剪藏文章（增量加载落库前防并发删除/进回收站）。
    pub(crate) fn article_still_active(&self, article_id: &str) -> Result<bool> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM items
             WHERE id=?1 AND kind='article' AND deleted_at IS NULL",
            params![article_id],
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }

    /// 派生配图目录一页（JOIN 活跃文章元数据，按文章时间倒序与正文顺序）。
    pub(crate) fn clip_image_rows_page(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<ClipImageRow>> {
        let limit = limit.max(1) as i64;
        let offset = offset as i64;
        let mut stmt = self.conn.prepare(
            "SELECT c.article_id, c.dest, c.slot_index, c.slot_total, c.width, c.height,
                    i.title, i.author, i.source_url, i.added_at, i.published_at
             FROM clip_image_rows c
             JOIN items i ON i.id = c.article_id
             WHERE i.kind = 'article' AND i.deleted_at IS NULL
             ORDER BY i.added_at DESC, i.id ASC, c.slot_index ASC, c.dest ASC
             LIMIT ?1 OFFSET ?2",
        )?;
        let rows = stmt.query_map(params![limit, offset], |row| {
            let mut title: String = row.get(6)?;
            let mut author: Option<String> = row.get(7)?;
            let mut source_url: Option<String> = row.get(8)?;
            scrub_public_text(&mut title);
            scrub_public_opt(&mut author);
            scrub_public_opt(&mut source_url);
            Ok(ClipImageRow {
                article_id: row.get(0)?,
                dest: row.get(1)?,
                slot_index: row.get::<_, i64>(2)?.max(0) as u32,
                slot_total: row.get::<_, i64>(3)?.max(0) as u32,
                width: row.get::<_, i64>(4)?.max(0) as u32,
                height: row.get::<_, i64>(5)?.max(0) as u32,
                article_title: title,
                author,
                source_url,
                added_at: row.get(9)?,
                published_at: row.get(10)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// 派生配图目录的活跃条目总数。
    pub(crate) fn clip_image_row_count(&self) -> Result<usize> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM clip_image_rows c
             JOIN items i ON i.id = c.article_id
             WHERE i.kind = 'article' AND i.deleted_at IS NULL",
            [],
            |row| row.get(0),
        )?;
        Ok(count.max(0) as usize)
    }

    /// 仍待写入配图派生缓存的活跃文章数。
    pub(crate) fn clip_pending_article_count(&self) -> Result<usize> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM items i
             WHERE i.kind = 'article' AND i.deleted_at IS NULL
               AND NOT EXISTS (
                   SELECT 1 FROM clip_article_cache c WHERE c.article_id = i.id
               )",
            [],
            |row| row.get(0),
        )?;
        Ok(count.max(0) as usize)
    }

    /// 读取失败而标记不可读的活跃文章数。
    pub(crate) fn clip_unreadable_article_count(&self) -> Result<usize> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM clip_article_cache c
             JOIN items i ON i.id = c.article_id
             WHERE c.unreadable != 0 AND i.kind = 'article' AND i.deleted_at IS NULL",
            [],
            |row| row.get(0),
        )?;
        Ok(count.max(0) as usize)
    }

    /// 定位条目所需字段。
    pub(crate) fn row(&self, id: &str) -> Result<Option<IndexedRow>> {
        Ok(self
            .conn
            .query_row(
                "SELECT added_at, deleted_at, sha256 FROM items WHERE id = ?1",
                params![id],
                |row| {
                    Ok(IndexedRow {
                        added_at: row.get(0)?,
                        deleted_at: row.get(1)?,
                        sha256: row.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    /// 全部已关联 Quiet 且未删除的条目 `(id, title)`，供启动扫描。
    pub(crate) fn quiet_linked_rows(&self) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title FROM items
             WHERE quiet_path != '' AND deleted_at IS NULL
             ORDER BY added_at DESC",
        )?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// 已有条目的正文索引；用于 patch/trash 时保留文章正文。
    fn stored_article_text(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT article_text FROM items WHERE id=?1",
                params![id],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// 正文文件被整体替换后刷新 FTS 正文行与正文缓存列，让全文搜索立即命中新内容。
    pub(crate) fn update_article_body(&self, id: &str, markdown: &str) -> Result<()> {
        let markdown = article::scrub_share_token_urls_in_text(markdown);
        let body = article::index_text(&markdown);
        self.conn.execute(
            "UPDATE items SET article_text=?2 WHERE id=?1",
            params![id, truncate_text(&body)],
        )?;
        refresh_body_row(&self.conn, id, &body)
    }

    /// 写入或替换一条索引。`article_text` 为 `None` 时沿用库里已有的正文。
    ///
    /// 凭正文提供的更新会同步正文副表；沿用旧正文时不重写副表（内容未变，
    /// 缺失的副表行由后台回填补齐）。
    pub(crate) fn upsert(
        &self,
        item: &ItemJson,
        trashed: bool,
        article_text: Option<&str>,
    ) -> Result<()> {
        let mut clean = item.clone();
        crate::model::scrub_public_item_fields(&mut clean);
        let item = &clean;
        let cleaned_article_text = article_text
            .map(crate::article::scrub_share_token_urls_in_text);
        let text = match cleaned_article_text.as_deref() {
            Some(text) => text.to_string(),
            None => self.stored_article_text(&item.id)?.unwrap_or_default(),
        };
        let stored_text = crate::article::scrub_share_token_urls_in_text(&text);
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut inserter = ItemInserter::new(&tx);
            inserter.insert(
                item,
                trashed,
                &stored_text,
                cleaned_article_text.as_deref(),
            )?;
        }
        self.remember_item_schema(&tx, item, trashed)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn upsert_recovered_item(&self, item: &ItemJson, dir: &Path, trashed: bool) -> Result<()> {
        let mut clean = item.clone();
        crate::model::scrub_public_item_fields(&mut clean);
        let item = &clean;
        let (text, slots) = scanned_article_data(item, dir);
        let tx = self.conn.unchecked_transaction()?;
        ItemInserter::new(&tx).insert(item, trashed, text.as_deref().unwrap_or(""), text.as_deref())?;
        if item.kind == ItemKind::Article {
            replace_clip_rows_conn(&tx, &item.id, &slots)?;
        }
        self.remember_item_schema(&tx, item, trashed)?;
        tx.commit()?;
        Ok(())
    }

    /// 文章去重候选：规范化 URL + markdown sha256（含回收站，是否可用由上层按条目类型筛选）。
    /// 同时兼容升级前写入的旧 `source_url_norm`（不改写旧记录/不重建旧索引）。
    pub(crate) fn article_ids_by_source_url_and_sha(
        &self,
        source_url_norm: &str,
        sha256: &str,
    ) -> Result<Vec<ItemId>> {
        if source_url_norm.is_empty() || sha256.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT id, source_url_norm FROM items
             WHERE kind='article' AND sha256=?1 AND source_url_norm != ''
             ORDER BY deleted_at IS NOT NULL, added_at DESC",
        )?;
        let rows = stmt.query_map(params![sha256], |row| {
            Ok((row.get::<_, ItemId>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, stored_norm) = row?;
            if article::source_url_norms_equivalent(&stored_norm, source_url_norm) {
                out.push(id);
            }
        }
        Ok(out)
    }

    /// 视频去重：同一来源页面的视频剪藏只存一条（含回收站，避免删了又秒存出重复）。
    pub(crate) fn find_video_duplicate(&self, source_url_norm: &str) -> Result<Option<ItemId>> {
        if source_url_norm.is_empty() {
            return Ok(None);
        }
        let exact: Option<ItemId> = self
            .conn
            .query_row(
                "SELECT id FROM items
                 WHERE kind='video' AND source_url_norm=?1
                 ORDER BY deleted_at IS NOT NULL, added_at DESC LIMIT 1",
                params![source_url_norm],
                |row| row.get(0),
            )
            .optional()?;
        if exact.is_some() {
            return Ok(exact);
        }
        let mut stmt = self.conn.prepare(
            "SELECT id, source_url_norm FROM items
             WHERE kind='video' AND source_url_norm != ''
             ORDER BY deleted_at IS NOT NULL, added_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, ItemId>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (id, stored_norm) = row?;
            if article::source_url_norms_equivalent(&stored_norm, source_url_norm) {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    /// 同来源 URL 的全部文章条目（非回收站优先、新条目在前）：供 AI 对话续存按范围筛选。
    pub(crate) fn article_ids_by_source_url(&self, source_url_norm: &str) -> Result<Vec<ItemId>> {
        if source_url_norm.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT id, source_url_norm FROM items
             WHERE kind='article' AND source_url_norm != ''
             ORDER BY deleted_at IS NOT NULL, added_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, ItemId>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, stored_norm) = row?;
            if article::source_url_norms_equivalent(&stored_norm, source_url_norm) {
                out.push(id);
            }
        }
        Ok(out)
    }

    /// 按规范化来源 URL 查找未进回收站的条目（供浏览器扩展去重提示）。
    pub(crate) fn find_by_source_url(&self, source_url_norm: &str) -> Result<Option<ItemId>> {
        if source_url_norm.is_empty() {
            return Ok(None);
        }
        let exact: Option<ItemId> = self
            .conn
            .query_row(
                "SELECT id FROM items
                 WHERE deleted_at IS NULL AND source_url_norm=?1
                 ORDER BY CASE WHEN kind='article' THEN 0 ELSE 1 END, added_at DESC
                 LIMIT 1",
                params![source_url_norm],
                |row| row.get(0),
            )
            .optional()?;
        if exact.is_some() {
            return Ok(exact);
        }
        let mut stmt = self.conn.prepare(
            "SELECT id, source_url_norm FROM items
             WHERE deleted_at IS NULL AND source_url_norm != ''
             ORDER BY CASE WHEN kind='article' THEN 0 ELSE 1 END, added_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, ItemId>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (id, stored_norm) = row?;
            if article::source_url_norms_equivalent(&stored_norm, source_url_norm) {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    /// 只更新可编辑字段，避免重复写 colors。
    pub(crate) fn update_fields(&self, item: &ItemJson, trashed: bool) -> Result<()> {
        let mut clean = item.clone();
        crate::model::scrub_public_item_fields(&mut clean);
        let item = &clean;
        let added_at = rfc3339_to_ms(&item.added_at)
            .ok_or_else(|| CoreError::Corrupt(format!("条目 {} 的 added_at 无效", item.id)))?;
        let deleted_at = item
            .deleted_at
            .as_deref()
            .and_then(rfc3339_to_ms)
            .or(if trashed { Some(now_ms()) } else { None });
        let tags = normalize_tags(&item.tags);
        let palette = item.palette.join(" ");
        let article_text = self.stored_article_text(&item.id)?.unwrap_or_default();
        let article_text = crate::article::scrub_share_token_urls_in_text(&article_text);
        let search = combined_search(item, &article_text);
        let source_url_norm = article::normalize_url(item.source_url.as_deref());
        let has_cover = item
            .cover
            .as_deref()
            .map(|c| !c.trim().is_empty())
            .unwrap_or(false) as i64;
        let video_file = effective_video_file(item);
        let duration_ms = effective_duration_ms(item) as i64;
        let platform = effective_platform(item);
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE items SET title=?2, note=?3, ext=?4, width=?5, height=?6, bytes=?7,
                added_at=?8, favorite=?9, deleted_at=?10, original_filename=?11,
                source_path=?12, source_url=?13, palette=?14, search=?15, status=?16,
                kind=?17, source_url_norm=?18, author=?19, excerpt=?20, reading_min=?21,
                read=?22, highlight_count=?23, has_cover=?24, duration_ms=?25, site_icon=?26,
                platform=?27, video_file=?28, sha256=?29, quiet_path=?30, expected_bytes=?31,
                rating=?32, published_at=?33, palette_version=?34, is_live_photo=?35,
                live_photo_video=?36
             WHERE id=?1",
            params![
                item.id,
                item.title,
                item.note,
                item.ext.to_lowercase(),
                item.width,
                item.height,
                item.bytes as i64,
                added_at,
                item.favorite as i64,
                deleted_at,
                item.original_filename,
                item.source_path,
                item.source_url,
                palette,
                search,
                item.status.as_json(),
                item.kind.as_json(),
                source_url_norm,
                item.author,
                item.excerpt,
                item.reading_min as i64,
                item.read as i64,
                item.highlights.len() as i64,
                has_cover,
                duration_ms,
                item.site_icon,
                platform,
                video_file,
                item.sha256.to_lowercase(),
                item.quiet_doc.as_ref().map(|q| q.path.as_str()).unwrap_or(""),
                item.expected_bytes.unwrap_or(0) as i64,
                item.rating.min(5) as i64,
                item.published_at,
                item.palette_version as i64,
                item.is_live_photo as i64,
                item.live_photo_video,
            ],
        )?;
        tx.execute("DELETE FROM item_tags WHERE item_id=?1", params![item.id])?;
        for tag in &tags {
            insert_tag(&tx, &item.id, tag)?;
        }
        tx.execute(
            "DELETE FROM item_folders WHERE item_id=?1",
            params![item.id],
        )?;
        for folder in &item.folders {
            insert_folder(&tx, &item.id, folder)?;
        }
        replace_item_colors(&tx, &item.id, &item.palette)?;
        replace_item_sources(&tx, &item.id, &item.sources)?;
        tx.execute("DELETE FROM items_fts WHERE id=?1", params![item.id])?;
        insert_fts(&tx, &item.id, &search)?;
        self.remember_item_schema(&tx, item, trashed)?;
        tx.commit()?;
        Ok(())
    }

    /// 删除一条索引。
    pub(crate) fn delete(&self, id: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM item_schema_files WHERE item_id=?1", params![id])?;
        tx.execute("DELETE FROM items WHERE id=?1", params![id])?;
        tx.execute("DELETE FROM item_tags WHERE item_id=?1", params![id])?;
        tx.execute("DELETE FROM item_folders WHERE item_id=?1", params![id])?;
        tx.execute("DELETE FROM item_colors WHERE item_id=?1", params![id])?;
        tx.execute(
            "DELETE FROM clip_image_rows WHERE article_id=?1",
            params![id],
        )?;
        tx.execute(
            "DELETE FROM clip_article_cache WHERE article_id=?1",
            params![id],
        )?;
        tx.execute(
            "DELETE FROM item_sources WHERE gallery_item_id=?1 OR article_id=?1",
            params![id],
        )?;
        tx.execute("DELETE FROM items_fts WHERE id=?1", params![id])?;
        if let Some(rowid) = body_rowid(&tx, id)? {
            tx.execute("DELETE FROM items_fts_body WHERE rowid=?1", params![rowid])?;
            tx.execute("DELETE FROM body_rows WHERE item_id=?1", params![id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// 某组文件夹下挂着的条目 ID。
    pub(crate) fn item_ids_with_tag(&self, tag: &str, scope: ScopeFilter) -> Result<Vec<ItemId>> {
        let scope_sql = scope_clause(Some(scope), "i");
        let sql = format!(
            "SELECT DISTINCT t.item_id
             FROM item_tags t
             JOIN items i ON i.id = t.item_id
             WHERE t.tag = ?1 AND {scope_sql}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![tag], |row| row.get(0))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub(crate) fn item_ids_in_folders(&self, folders: &[FolderId]) -> Result<Vec<ItemId>> {
        if folders.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT DISTINCT item_id FROM item_folders WHERE folder_id IN ({})",
            placeholders(folders.len())
        );
        let values: Vec<Value> = folders
            .iter()
            .map(|folder| Value::Text(folder.clone()))
            .collect();
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(values.iter()), |row| row.get(0))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// 删除文件夹时清掉所有归属关系；条目本身保留。
    pub(crate) fn remove_folder_assignments(&self, folders: &[FolderId]) -> Result<()> {
        if folders.is_empty() {
            return Ok(());
        }
        let placeholders = placeholders(folders.len());
        let sql = format!("DELETE FROM item_folders WHERE folder_id IN ({placeholders})");
        let values: Vec<Value> = folders
            .iter()
            .map(|folder| Value::Text(folder.clone()))
            .collect();
        self.conn.execute(&sql, params_from_iter(values.iter()))?;
        Ok(())
    }

    /// 侧栏计数。归档与回收站互不重复计入。
    pub(crate) fn counts_for(&self, scope: Option<ScopeFilter>) -> Result<Counts> {
        let scope_sql = scope_clause(scope, "items");
        let sql = format!(
            r#"
            SELECT
                COALESCE(SUM(CASE WHEN deleted_at IS NULL
                    AND status IN ('inbox','filed') THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN deleted_at IS NULL
                    AND status='inbox' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN deleted_at IS NULL
                    AND status='archived' THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN deleted_at IS NULL
                    AND status IN ('inbox','filed') AND favorite=1 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN deleted_at IS NULL
                    AND status IN ('inbox','filed') AND NOT EXISTS (
                        SELECT 1 FROM item_folders f WHERE f.item_id=items.id)
                    THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN deleted_at IS NULL
                    AND status IN ('inbox','filed') AND NOT EXISTS (
                        SELECT 1 FROM item_tags t WHERE t.item_id=items.id)
                    THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN deleted_at IS NULL
                    AND status IN ('inbox','filed') AND read=0 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN deleted_at IS NULL
                    AND status IN ('inbox','filed') AND highlight_count > 0 THEN 1 ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN deleted_at IS NOT NULL THEN 1 ELSE 0 END), 0)
            FROM items
            WHERE {scope_sql}
            "#
        );
        let (all, inbox, archived, favorite, uncategorized, untagged, unread, highlighted, trashed) =
            self.conn.query_row(&sql, [], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, i64>(8)?,
                ))
            })?;
        Ok(Counts {
            all: all as usize,
            inbox: inbox as usize,
            archived: archived as usize,
            favorite: favorite as usize,
            uncategorized: uncategorized as usize,
            untagged: untagged as usize,
            unread: unread as usize,
            highlighted: highlighted as usize,
            trashed: trashed as usize,
        })
    }

    /// 标签云。
    pub(crate) fn tags_for(&self, scope: Option<ScopeFilter>) -> Result<Vec<TagCount>> {
        let scope_sql = scope_clause(scope, "i");
        let sql = format!(
            r#"
            SELECT t.tag, COUNT(*)
            FROM item_tags t
            JOIN items i ON i.id = t.item_id
            WHERE i.deleted_at IS NULL AND i.status IN ('inbox','filed') AND {scope_sql}
            GROUP BY t.tag
            ORDER BY COUNT(*) DESC, t.tag ASC
            "#
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |row| {
            Ok(TagCount {
                name: row.get(0)?,
                count: row.get::<_, i64>(1)? as usize,
                icon: None,
                color: None,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// 每个文件夹（含全部子文件夹）去重后的条目数，与点击父文件夹的查询结果一致。
    pub(crate) fn folder_counts_for(
        &self,
        library: &LibraryJson,
        scope: Option<ScopeFilter>,
    ) -> Result<Vec<(FolderId, usize)>> {
        let scope_sql = scope_clause(scope, "i");
        let sql = format!(
            r#"
            SELECT f.folder_id, f.item_id
            FROM item_folders f
            JOIN items i ON i.id = f.item_id
            WHERE i.deleted_at IS NULL AND i.status IN ('inbox','filed') AND {scope_sql}
            "#
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let mut by_folder: std::collections::HashMap<FolderId, std::collections::HashSet<ItemId>> =
            std::collections::HashMap::new();
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (fid, iid) = row?;
            by_folder.entry(fid).or_default().insert(iid);
        }
        let mut out = Vec::with_capacity(library.folders.len());
        for record in &library.folders {
            let mut merged: std::collections::HashSet<&ItemId> = std::collections::HashSet::new();
            for sub in library.subtree_ids(&record.id) {
                if let Some(set) = by_folder.get(&sub) {
                    merged.extend(set.iter());
                }
            }
            out.push((record.id.clone(), merged.len()));
        }
        Ok(out)
    }

    /// 分页查询。
    pub(crate) fn query(
        &self,
        filter: &Filter,
        sort: Sort,
        offset: usize,
        limit: usize,
        library: &LibraryJson,
    ) -> Result<Page> {
        let mut where_parts: Vec<String> = Vec::new();
        let mut values: Vec<Value> = Vec::new();

        if filter.trashed {
            where_parts.push("i.deleted_at IS NOT NULL".to_string());
        } else {
            where_parts.push("i.deleted_at IS NULL".to_string());
            // trashed > archived > 默认 > inbox。
            if filter.archived {
                where_parts.push("i.status = 'archived'".to_string());
            } else if filter.inbox {
                where_parts.push("i.status = 'inbox'".to_string());
            } else {
                where_parts.push("i.status IN ('inbox','filed')".to_string());
            }
        }

        where_parts.push(scope_clause(filter.scope, "i").to_string());
        if let Some(kind) = filter.kind {
            where_parts.push("i.kind = ?".to_string());
            values.push(Value::Text(kind.as_json().to_string()));
        }
        if let Some(orientation) = filter.orientation {
            match orientation {
                crate::api::OrientationFilter::Landscape => {
                    where_parts.push("i.width > i.height AND i.width > 0".to_string());
                }
                crate::api::OrientationFilter::Portrait => {
                    where_parts.push("i.height > i.width AND i.height > 0".to_string());
                }
            }
        }
        if filter.favorite {
            where_parts.push("i.favorite = 1".to_string());
        }
        if filter.unread {
            where_parts.push("i.read = 0".to_string());
        }
        if filter.has_highlights {
            where_parts.push("i.highlight_count > 0".to_string());
        }
        if filter.uncategorized {
            where_parts
                .push("NOT EXISTS (SELECT 1 FROM item_folders f WHERE f.item_id=i.id)".to_string());
        }
        if filter.untagged {
            where_parts
                .push("NOT EXISTS (SELECT 1 FROM item_tags t WHERE t.item_id=i.id)".to_string());
        }

        if let Some(rating) = filter.rating {
            match rating {
                crate::api::RatingFilter::Unrated => where_parts.push("i.rating = 0".to_string()),
                crate::api::RatingFilter::AtLeast(min) => {
                    where_parts.push("i.rating >= ?".to_string());
                    values.push(Value::Integer(min.clamp(1, 5) as i64));
                }
            }
        }

        let text = filter.text.trim().to_lowercase();
        if !text.is_empty() {
            // 图库按原文找图：同时匹配图片自身字段与「引用了这张图」的剪藏文章元数据/正文。
            let linked_source = filter.scope == Some(ScopeFilter::Gallery);
            for token in text.split_whitespace() {
                let like = format!("%{}%", escape_like(token));
                let (item_clause, item_value) = if token.chars().count() >= 3 {
                    (
                        "i.id IN (SELECT id FROM items_fts WHERE items_fts MATCH ?)".to_string(),
                        format!("\"{}\"", token.replace('"', "\"\"")),
                    )
                } else {
                    (
                        "i.search LIKE ? ESCAPE '\\'".to_string(),
                        like.clone(),
                    )
                };
                if linked_source {
                    where_parts.push(format!(
                        "({item_clause} OR EXISTS (SELECT 1 FROM item_sources s                          JOIN items src ON src.id = s.article_id                          WHERE s.gallery_item_id = i.id AND s.library_id = ?                            AND src.deleted_at IS NULL AND src.kind = 'article'                            AND (src.title LIKE ? ESCAPE '\\' OR IFNULL(src.author,'') LIKE ? ESCAPE '\\'                                 OR IFNULL(src.source_url,'') LIKE ? ESCAPE '\\'                                 OR src.search LIKE ? ESCAPE '\\')))"
                    ));
                    values.push(Value::Text(item_value));
                    values.push(Value::Text(library.id.clone()));
                    for _ in 0..4 {
                        values.push(Value::Text(like.clone()));
                    }
                } else {
                    where_parts.push(item_clause);
                    values.push(Value::Text(item_value));
                }
            }
        }

        for tag in normalize_tags(&filter.tags) {
            where_parts.push(
                "EXISTS (SELECT 1 FROM item_tags t WHERE t.item_id=i.id AND t.tag=?)".to_string(),
            );
            values.push(Value::Text(tag));
        }

        if !filter.folders.is_empty() {
            let mut expanded: Vec<FolderId> = Vec::new();
            for folder in &filter.folders {
                for id in library.subtree_ids(folder) {
                    if !expanded.contains(&id) {
                        expanded.push(id);
                    }
                }
            }
            where_parts.push(format!(
                "EXISTS (SELECT 1 FROM item_folders f WHERE f.item_id=i.id AND f.folder_id IN ({}))",
                placeholders(expanded.len())
            ));
            values.extend(expanded.into_iter().map(Value::Text));
        }

        let colors: Vec<color::ColorEntry> = filter
            .colors
            .iter()
            .filter_map(|color| classify_hex(color))
            .collect();
        if !colors.is_empty() {
            // 有彩色按 OKLCH 色系匹配，无彩色按 OKLab 明度容差匹配；两者严格隔离。
            let mut color_clauses = Vec::with_capacity(colors.len());
            for query in &colors {
                if query.chromatic {
                    color_clauses.push("(c.kind = 1 AND c.family = ?)".to_string());
                    values.push(Value::Integer(query.family as i64));
                } else {
                    color_clauses.push("(c.kind = 0 AND c.l BETWEEN ? AND ?)".to_string());
                    let lo = query.l_milli - color::NEUTRAL_L_TOLERANCE_MILLI;
                    let hi = query.l_milli + color::NEUTRAL_L_TOLERANCE_MILLI;
                    values.push(Value::Integer(lo as i64));
                    values.push(Value::Integer(hi as i64));
                }
            }
            where_parts.push(format!(
                "EXISTS (SELECT 1 FROM item_colors c WHERE c.item_id=i.id AND ({}))",
                color_clauses.join(" OR ")
            ));
        }

        if !filter.exts.is_empty() {
            let exts: Vec<String> = filter
                .exts
                .iter()
                .map(|ext| ext.trim().trim_start_matches('.').to_lowercase())
                .filter(|ext| !ext.is_empty())
                .collect();
            if !exts.is_empty() {
                where_parts.push(format!("i.ext IN ({})", placeholders(exts.len())));
                values.extend(exts.into_iter().map(Value::Text));
            }
        }

        let where_sql = where_parts.join(" AND ");
        let count_sql = format!("SELECT COUNT(*) FROM items i WHERE {where_sql}");
        let total: i64 =
            self.conn
                .query_row(&count_sql, params_from_iter(values.iter()), |row| {
                    row.get(0)
                })?;

        let order = match sort {
            Sort::AddedDesc => "i.added_at DESC, i.rowid DESC",
            Sort::AddedAsc => "i.added_at ASC, i.rowid ASC",
            Sort::TitleAsc => "i.title COLLATE NOCASE ASC, i.added_at DESC",
            Sort::TitleDesc => "i.title COLLATE NOCASE DESC, i.added_at DESC",
            Sort::SizeDesc => "i.bytes DESC, i.added_at DESC",
            Sort::SizeAsc => "i.bytes ASC, i.added_at DESC",
        };
        let page_sql = format!(
            "SELECT {SUMMARY_COLUMNS}
             FROM items i WHERE {where_sql} ORDER BY {order} LIMIT ? OFFSET ?"
        );
        let mut page_values = values.clone();
        page_values.push(Value::Integer(limit as i64));
        page_values.push(Value::Integer(offset as i64));

        let mut stmt = self.conn.prepare(&page_sql)?;
        let rows = stmt.query_map(params_from_iter(page_values.iter()), summary_from_row)?;
        let mut items = rows.collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);
        self.load_tags_for(&mut items)?;

        Ok(Page {
            items,
            total: total as usize,
        })
    }

    /// 全局搜索面板：标题/元数据命中（时间倒序）与「仅正文命中」（bm25 相关度）。
    ///
    /// 标题组把每个词都限定在元数据列（标题/备注/文件名/链接/作者/标签；
    /// 文章的摘要视为正文、图片与视频的摘要仍算元数据）内，
    /// 与旧 `search` 列（混入正文）不同；正文组只收 3 字以上词命中的条目，
    /// 2 字以下沿用 P1 的 LIKE 语义限定，但无法给出摘要，不进正文组。
    pub(crate) fn search_groups(
        &self,
        text: &str,
        scope: Option<ScopeFilter>,
        per_group: usize,
    ) -> Result<SearchGroups> {
        let per_group = per_group.max(1);
        let tokens: Vec<String> = text
            .trim()
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if tokens.is_empty() {
            return Ok(SearchGroups::default());
        }
        let base = format!(
            "i.deleted_at IS NULL AND i.status IN ('inbox','filed') AND {}",
            scope_clause(scope, "i")
        );

        // 每个词的「元数据命中」条件；标题组全都要满足，正文组用它做排除。
        // 文章的摘要就是正文前缀，正文组已有摘要与高亮，摘要不按元数据算，
        // 否则正文命中会被整批误分进标题组；视频/图片没有正文，摘要仍算元数据。
        let mut meta_clauses: Vec<String> = Vec::new();
        let mut meta_values: Vec<Value> = Vec::new();
        for token in &tokens {
            let like = Value::Text(format!("%{}%", escape_like(token)));
            meta_clauses.push(
                "(i.title LIKE ? ESCAPE '\\' OR i.note LIKE ? ESCAPE '\\'
                  OR i.original_filename LIKE ? ESCAPE '\\'
                  OR IFNULL(i.source_url,'') LIKE ? ESCAPE '\\'
                  OR IFNULL(i.author,'') LIKE ? ESCAPE '\\'
                  OR (i.kind != 'article' AND IFNULL(i.excerpt,'') LIKE ? ESCAPE '\\')
                  OR EXISTS (SELECT 1 FROM item_tags t
                             WHERE t.item_id = i.id AND t.tag LIKE ? ESCAPE '\\'))"
                    .to_string(),
            );
            for _ in 0..7 {
                meta_values.push(like.clone());
            }
        }
        let meta_sql = meta_clauses.join(" AND ");

        // ---- 标题组（时间倒序）----
        let title_where = format!("{base} AND {meta_sql}");
        let count_sql = format!("SELECT COUNT(*) FROM items i WHERE {title_where}");
        let title_total: i64 =
            self.conn
                .query_row(&count_sql, params_from_iter(meta_values.iter()), |row| {
                    row.get(0)
                })?;
        let page_sql = format!(
            "SELECT {SUMMARY_COLUMNS} FROM items i
             WHERE {title_where}
             ORDER BY i.added_at DESC, i.rowid DESC LIMIT ?"
        );
        let mut title_values = meta_values.clone();
        title_values.push(Value::Integer(per_group as i64));
        let mut stmt = self.conn.prepare(&page_sql)?;
        let rows = stmt.query_map(params_from_iter(title_values.iter()), summary_from_row)?;
        let mut title_hits = rows.collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);
        self.load_tags_for(&mut title_hits)?;

        // ---- 正文组（相关度）----
        let mut body_hits: Vec<BodyHit> = Vec::new();
        let mut body_total = 0usize;
        let fts_tokens: Vec<&String> = tokens.iter().filter(|t| t.chars().count() >= 3).collect();
        let short_tokens: Vec<&String> = tokens.iter().filter(|t| t.chars().count() < 3).collect();
        if !fts_tokens.is_empty() {
            let match_expr = fts_tokens
                .iter()
                .map(|token| format!("\"{}\"", token.replace('"', "\"\"")))
                .collect::<Vec<_>>()
                .join(" ");
            // 短词与长词同组时也必须落在正文列：混合查询不能把短词放宽到元数据。
            let mut short_clauses: Vec<String> = Vec::new();
            let mut short_values: Vec<Value> = Vec::new();
            for token in &short_tokens {
                short_clauses.push("i.article_text LIKE ? ESCAPE '\\'".to_string());
                short_values.push(Value::Text(format!("%{}%", escape_like(token))));
            }
            let short_sql = if short_clauses.is_empty() {
                String::new()
            } else {
                format!(" AND {}", short_clauses.join(" AND "))
            };
            let body_where = format!(
                "items_fts_body MATCH ? AND {base}{short_sql} AND NOT ({meta_sql})"
            );

            let count_sql = format!(
                "SELECT COUNT(*) FROM items_fts_body
                 JOIN items i ON i.id = items_fts_body.id
                 WHERE {body_where}"
            );
            let mut count_values: Vec<Value> = vec![Value::Text(match_expr.clone())];
            count_values.extend(short_values.iter().cloned());
            count_values.extend(meta_values.iter().cloned());
            let total: i64 =
                self.conn
                    .query_row(&count_sql, params_from_iter(count_values.iter()), |row| {
                        row.get(0)
                    })?;
            body_total = total as usize;

            let page_sql = format!(
                "SELECT i.id, i.title,
                        snippet(items_fts_body, 1, char(1), char(2), '…', 24),
                        bm25(items_fts_body)
                 FROM items_fts_body
                 JOIN items i ON i.id = items_fts_body.id
                 WHERE {body_where}
                 ORDER BY bm25(items_fts_body), i.added_at DESC
                 LIMIT ?"
            );
            let mut page_values = count_values;
            page_values.push(Value::Integer(per_group as i64));
            let mut stmt = self.conn.prepare(&page_sql)?;
            let rows = stmt.query_map(params_from_iter(page_values.iter()), |row| {
                Ok(BodyHit {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    snippet: row.get(2)?,
                })
            })?;
            body_hits = rows.collect::<std::result::Result<Vec<_>, _>>()?;
        } else if !short_tokens.is_empty() {
            // 只有 1–2 字短词（中文正文常见）时不能整组缺席：改走正文列 LIKE，
            // 每个词都必须出现在正文里，摘要围绕首个命中在 Rust 侧生成并打标记。
            let mut short_clauses: Vec<String> = Vec::new();
            let mut short_values: Vec<Value> = Vec::new();
            for token in &short_tokens {
                short_clauses.push("i.article_text LIKE ? ESCAPE '\\'".to_string());
                short_values.push(Value::Text(format!("%{}%", escape_like(token))));
            }
            let body_where = format!(
                "{base} AND {} AND NOT ({meta_sql})",
                short_clauses.join(" AND ")
            );
            let count_sql = format!("SELECT COUNT(*) FROM items i WHERE {body_where}");
            let mut count_values = short_values.clone();
            count_values.extend(meta_values.iter().cloned());
            let total: i64 =
                self.conn
                    .query_row(&count_sql, params_from_iter(count_values.iter()), |row| {
                        row.get(0)
                    })?;
            body_total = total as usize;

            let page_sql = format!(
                "SELECT i.id, i.title, i.article_text FROM items i
                 WHERE {body_where}
                 ORDER BY i.added_at DESC, i.rowid DESC LIMIT ?"
            );
            let mut page_values = count_values;
            page_values.push(Value::Integer(per_group as i64));
            let mut stmt = self.conn.prepare(&page_sql)?;
            let rows = stmt.query_map(params_from_iter(page_values.iter()), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (id, title, article_text) = row?;
                let cleaned_text = crate::article::scrub_share_token_urls_in_text(&article_text);
                let snippet_source = if cleaned_text == article_text {
                    article_text.as_str()
                } else {
                    cleaned_text.as_str()
                };
                body_hits.push(BodyHit {
                    id,
                    title,
                    snippet: short_body_snippet(snippet_source, &short_tokens),
                });
            }
        }

        if !body_hits.is_empty() {
            let token_refs: Vec<&String> = tokens.iter().collect();
            let mut text_stmt = self
                .conn
                .prepare("SELECT article_text FROM items WHERE id = ?1")?;
            for hit in &mut body_hits {
                if let Ok(article_text) = text_stmt
                    .query_row([&hit.id], |row| row.get::<_, String>(0))
                {
                    let cleaned_text =
                        crate::article::scrub_share_token_urls_in_text(&article_text);
                    if cleaned_text != article_text {
                        hit.snippet = short_body_snippet(&cleaned_text, &token_refs);
                    }
                }
            }
        }
        for hit in &mut body_hits {
            scrub_public_text(&mut hit.title);
            scrub_public_text(&mut hit.snippet);
        }
        Ok(SearchGroups {
            title_hits,
            title_total: title_total as usize,
            body_hits,
            body_total,
            ..SearchGroups::default()
        })
    }

    /// 可能有批注命中的条目（`highlight_count > 0`），按添加时间倒序；具体引文/批注文本在条目 JSON 中核对。
    pub(crate) fn annotation_candidates(
        &self,
        scope: Option<ScopeFilter>,
    ) -> Result<Vec<(String, i64)>> {
        let base = format!(
            "i.deleted_at IS NULL AND i.status IN ('inbox','filed')
             AND i.highlight_count > 0 AND {}",
            scope_clause(scope, "i")
        );
        let sql = format!(
            "SELECT i.id, i.added_at FROM items i WHERE {base}
             ORDER BY i.added_at DESC, i.rowid DESC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let out = rows.collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(out)
    }

    /// 正文副表后台回填一步：最多处理 `limit` 条；返回处理数，0 表示已完成并落盘标记。
    ///
    /// 进度即副表内容本身（`id NOT IN`），进程中断/重启后天然续跑；
    /// 含回收站条目，恢复后无需补写。
    pub(crate) fn backfill_body_step(&self, limit: usize) -> Result<usize> {
        let limit = limit.max(1) as i64;
        let done: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key='body_backfill_done'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if done.as_deref() == Some("1") {
            return Ok(0);
        }
        // 游标保证每批只顺序扫一段 items，不重复读整表；`body_rows` 探测让
        // 回填期间新捕获（已自带正文行）的条目不重复写入。
        let cursor: i64 = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key='body_backfill_cursor'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let rows: Vec<(i64, String, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT rowid, id, article_text FROM items
                 WHERE rowid > ?1 AND article_text != ''
                   AND NOT EXISTS (SELECT 1 FROM body_rows r WHERE r.item_id = items.id)
                 ORDER BY rowid LIMIT ?2",
            )?;
            let mapped = stmt.query_map(params![cursor, limit], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            mapped.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let tx = self.conn.unchecked_transaction()?;
        let mut next_cursor = cursor;
        for (rowid, id, body) in &rows {
            refresh_body_row(&tx, id, body)?;
            next_cursor = next_cursor.max(*rowid);
        }
        let finished = (rows.len() as i64) < limit;
        if finished {
            // 走到表尾：把游标对齐到当前最大 rowid，并标记完成。
            let max_rowid: i64 = tx
                .query_row("SELECT COALESCE(MAX(rowid), 0) FROM items", [], |row| row.get(0))?;
            next_cursor = next_cursor.max(max_rowid);
        }
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES('body_backfill_cursor', ?1)",
            params![next_cursor.to_string()],
        )?;
        if finished {
            tx.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES('body_backfill_done', '1')",
                [],
            )?;
        }
        tx.commit()?;
        // 0 只表示「这次没有可处理的条目」，是调用方唯一的完成信号。
        Ok(rows.len())
    }

    /// 主色元数据后台回填候选：版本低于 `version` 且需要色板的条目（图片 / 视频与带封面的文章）。
    pub(crate) fn palette_backfill_candidates(
        &self,
        version: u32,
        limit: usize,
    ) -> Result<Vec<String>> {
        let limit = limit.max(1) as i64;
        let mut stmt = self.conn.prepare(
            "SELECT id FROM items
             WHERE palette_version < ?1
               AND (kind IN ('image', 'video') OR has_cover = 1)
             ORDER BY rowid ASC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![i64::from(version), limit], |row| {
            row.get::<_, String>(0)
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// 仅更新主色元数据、版本号与派生颜色表（后台重算用，不触碰其它索引字段）。
    pub(crate) fn update_palette(&self, item: &ItemJson) -> Result<()> {
        let palette = item.palette.join(" ");
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE items SET palette=?2, palette_version=?3 WHERE id=?1",
            params![item.id, palette, i64::from(item.palette_version)],
        )?;
        replace_item_colors(&tx, &item.id, &item.palette)?;
        self.remember_item_schema(&tx, item, item.deleted_at.is_some())?;
        tx.commit()?;
        Ok(())
    }

    /// 原始文件缺失或条目 JSON 损坏时清空该条目的派生颜色并标记版本，避免后台反复重试。
    pub(crate) fn mark_palette_unavailable(&self, item_id: &str, version: u32) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE items SET palette='', palette_version=?2 WHERE id=?1",
            params![item_id, i64::from(version)],
        )?;
        tx.execute(
            "DELETE FROM item_colors WHERE item_id=?1",
            params![item_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// 给一页摘要补标签（面板/列表共用）。
    fn load_tags_for(&self, items: &mut [ItemSummary]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let ids: Vec<Value> = items
            .iter()
            .map(|item| Value::Text(item.id.clone()))
            .collect();
        let sql = format!(
            "SELECT item_id, tag FROM item_tags WHERE item_id IN ({}) ORDER BY tag ASC",
            placeholders(ids.len())
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let tag_rows = stmt.query_map(params_from_iter(ids.iter()), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut tags: HashMap<String, Vec<String>> = HashMap::new();
        for row in tag_rows {
            let (id, tag) = row?;
            tags.entry(id).or_default().push(tag);
        }
        for item in items.iter_mut() {
            if let Some(mut tags) = tags.remove(&item.id) {
                for tag in &mut tags {
                    scrub_public_text(tag);
                }
                item.tags = tags;
            }
        }
        Ok(())
    }

    /// 批量查询当前未删除条目中以 `prefix` 开头的非空 `source_path`（去重）。
    /// 使用区分大小写的 B-tree 范围条件命中 `idx_items_source_path`，避免 `LIKE` 全表扫描与通配符转义偏差。
    pub(crate) fn source_paths_with_prefix(&self, prefix: &str) -> Result<Vec<String>> {
        if prefix.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        if let Some(upper) = next_prefix_string(prefix) {
            let mut stmt = self.conn.prepare(
                "SELECT DISTINCT source_path FROM items
                 WHERE deleted_at IS NULL AND source_path IS NOT NULL
                   AND source_path >= ?1 AND source_path < ?2",
            )?;
            let rows = stmt.query_map(params![prefix, upper], |row| row.get::<_, String>(0))?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT DISTINCT source_path FROM items
                 WHERE deleted_at IS NULL AND source_path IS NOT NULL AND source_path >= ?1",
            )?;
            let rows = stmt.query_map(params![prefix], |row| row.get::<_, String>(0))?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }
}

fn next_prefix_string(prefix: &str) -> Option<String> {
    let mut chars: Vec<char> = prefix.chars().collect();
    while let Some(last) = chars.pop() {
        let mut next_cp = last as u32 + 1;
        if (0xD800..=0xDFFF).contains(&next_cp) {
            next_cp = 0xE000;
        }
        if let Some(ch) = char::from_u32(next_cp) {
            chars.push(ch);
            return Some(chars.into_iter().collect());
        }
    }
    None
}

/// 列表摘要的播放文件：新条目读 `videos[]`，旧条目回退单槽 `video_file`。
fn effective_video_file(item: &ItemJson) -> Option<String> {
    item.video_file
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            item.videos.iter().find_map(|video| {
                video
                    .file
                    .as_deref()
                    .map(str::trim)
                    .filter(|path| !path.is_empty())
                    .map(ToOwned::to_owned)
            })
        })
}

/// 列表摘要的视频时长：新条目读 `videos[]`，旧条目回退单槽 `duration_ms`。
fn effective_duration_ms(item: &ItemJson) -> u64 {
    if item.duration_ms > 0 {
        return item.duration_ms;
    }
    item.videos
        .iter()
        .map(|video| video.duration_ms)
        .find(|duration| *duration > 0)
        .unwrap_or(0)
}

/// 列表摘要的平台：新条目读 `videos[]`，旧条目回退单槽 `platform`。
fn effective_platform(item: &ItemJson) -> Option<String> {
    item.platform
        .as_deref()
        .map(str::trim)
        .filter(|platform| !platform.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            item.videos
                .iter()
                .map(|video| video.platform.trim())
                .find(|platform| !platform.is_empty())
                .map(ToOwned::to_owned)
        })
}

/// 网格/面板摘要的统一取列顺序，与 `summary_from_row` 一一对应。
const SUMMARY_COLUMNS: &str = "i.id, i.title, i.kind, i.ext, i.width, i.height, i.bytes, i.added_at,
    i.favorite, i.palette, i.source_url, i.author, i.excerpt,
    i.reading_min, i.read, i.highlight_count, i.has_cover, i.duration_ms,
    i.site_icon, i.platform, i.video_file, i.expected_bytes, i.rating,
    i.is_live_photo, i.live_photo_video";

fn scrub_public_text(value: &mut String) {
    *value = crate::article::scrub_share_token_urls_in_text(value);
}

fn scrub_public_opt(value: &mut Option<String>) {
    if let Some(text) = value.as_mut() {
        scrub_public_text(text);
    }
}

fn scrub_summary_fields(item: &mut ItemSummary) {
    scrub_public_text(&mut item.title);
    scrub_public_opt(&mut item.source_url);
    scrub_public_opt(&mut item.author);
    scrub_public_opt(&mut item.excerpt);
    for tag in &mut item.tags {
        scrub_public_text(tag);
    }
}

fn summary_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ItemSummary> {
    let palette: String = row.get(9)?;
    let mut summary = ItemSummary {
        id: row.get(0)?,
        title: row.get(1)?,
        kind: ItemKind::from_json(row.get::<_, Option<String>>(2)?.as_deref()),
        ext: row.get(3)?,
        width: row.get(4)?,
        height: row.get(5)?,
        bytes: row.get::<_, i64>(6)? as u64,
        added_at: row.get(7)?,
        favorite: row.get::<_, i64>(8)? != 0,
        tags: Vec::new(),
        palette: palette
            .split_whitespace()
            .map(|color| color.to_string())
            .collect(),
        source_url: row.get(10)?,
        author: row.get(11)?,
        excerpt: row.get(12)?,
        reading_min: row.get::<_, i64>(13)? as u32,
        read: row.get::<_, i64>(14)? != 0,
        highlight_count: row.get::<_, i64>(15)? as usize,
        has_cover: row.get::<_, i64>(16)? != 0,
        site_icon: row.get::<_, Option<String>>(18)?.map(PathBuf::from),
        duration_ms: row.get::<_, i64>(17)?.max(0) as u64,
        platform: row.get(19)?,
        video_ready: row
            .get::<_, Option<String>>(20)?
            .map(|path| !path.trim().is_empty())
            .unwrap_or(false),
        expected_bytes: {
            let expected: i64 = row.get(21)?;
            (expected > 0).then_some(expected as u64)
        },
        origin: None,
        rating: row.get::<_, i64>(22)?.clamp(0, 5) as u8,
        is_live_photo: row.get::<_, i64>(23)? != 0,
        live_photo_video: row.get::<_, Option<String>>(24)?,
    };
    scrub_summary_fields(&mut summary);
    Ok(summary)
}

fn insert_tag(conn: &Connection, id: &str, tag: &str) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO item_tags(item_id, tag) VALUES(?1, ?2)",
        params![id, tag],
    )?;
    Ok(())
}

fn insert_folder(conn: &Connection, id: &str, folder: &str) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO item_folders(item_id, folder_id) VALUES(?1, ?2)",
        params![id, folder],
    )?;
    Ok(())
}

/// 重写某篇文章的派生配图槽位并标记已缓存（调用方负责事务语义）。
fn replace_clip_rows_conn(
    conn: &Connection,
    article_id: &str,
    slots: &[ArticleImageSlot],
) -> Result<()> {
    conn.execute(
        "DELETE FROM clip_image_rows WHERE article_id=?1",
        params![article_id],
    )?;
    for slot in slots {
        conn.execute(
            "INSERT OR REPLACE INTO clip_image_rows(
                article_id, dest, slot_index, slot_total, width, height
             ) VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                article_id,
                slot.dest,
                slot.index as i64,
                slot.total as i64,
                slot.width as i64,
                slot.height as i64,
            ],
        )?;
    }
    conn.execute(
        "INSERT OR REPLACE INTO clip_article_cache(article_id, unreadable) VALUES(?1, 0)",
        params![article_id],
    )?;
    Ok(())
}

/// 重写一条目的色板派生颜色（有彩色按色系，无彩色按 OKLab 明度；调用方负责事务）。
fn replace_item_colors(conn: &Connection, item_id: &str, palette: &[String]) -> Result<()> {
    conn.execute(
        "DELETE FROM item_colors WHERE item_id=?1",
        params![item_id],
    )?;
    for color in palette {
        let Some(entry) = classify_hex(color) else {
            continue;
        };
        conn.execute(
            "INSERT INTO item_colors(item_id, r, g, b, kind, family, l)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                item_id,
                entry.rgb[0] as i64,
                entry.rgb[1] as i64,
                entry.rgb[2] as i64,
                if entry.chromatic { 1i64 } else { 0i64 },
                entry.family as i64,
                entry.l_milli as i64,
            ],
        )?;
    }
    Ok(())
}

/// 重写某条图库图片的出处索引（派生数据，调用方负责事务）。
fn replace_item_sources(
    conn: &Connection,
    gallery_item_id: &str,
    sources: &[crate::api::ItemSourceRef],
) -> Result<()> {
    conn.execute(
        "DELETE FROM item_sources WHERE gallery_item_id=?1",
        params![gallery_item_id],
    )?;
    for source in sources {
        let article_id = source.article_id.trim();
        let dest = source.dest.trim();
        if article_id.is_empty() || dest.is_empty() {
            continue;
        }
        conn.execute(
            "INSERT OR IGNORE INTO item_sources(gallery_item_id, library_id, article_id, dest)
             VALUES(?1, ?2, ?3, ?4)",
            params![gallery_item_id, source.library_id, article_id, dest],
        )?;
    }
    Ok(())
}

fn insert_fts(conn: &Connection, id: &str, search: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO items_fts(id, search) VALUES(?1, ?2)",
        params![id, search],
    )?;
    Ok(())
}

/// 正文副表里这条记录的 FTS rowid（没有则 None）。
fn body_rowid(conn: &Connection, id: &str) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT fts_rowid FROM body_rows WHERE item_id=?1",
            params![id],
            |row| row.get(0),
        )
        .optional()?)
}

/// 重写一条正文副表行；空正文只清不插。
///
/// 走 `body_rows` 的 rowid 映射删除：FTS5 的 UNINDEXED 列没有索引，
/// 按 id 删除会扫描整张内容表；按 rowid 删除是索引查找。
fn refresh_body_row(conn: &Connection, id: &str, body: &str) -> Result<()> {
    if let Some(rowid) = body_rowid(conn, id)? {
        conn.execute("DELETE FROM items_fts_body WHERE rowid=?1", params![rowid])?;
        conn.execute("DELETE FROM body_rows WHERE item_id=?1", params![id])?;
    }
    if !body.trim().is_empty() {
        conn.execute(
            "INSERT INTO items_fts_body(id, body) VALUES(?1, ?2)",
            params![id, body],
        )?;
        let rowid = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO body_rows(item_id, fts_rowid) VALUES(?1, ?2)",
            params![id, rowid],
        )?;
    }
    Ok(())
}

fn combined_search(item: &ItemJson, article_text: &str) -> String {
    let mut search = item.search_text();
    if !article_text.is_empty() {
        search.push(' ');
        search.push_str(article_text);
    }
    search
}

fn truncate_text(value: &str) -> String {
    article::truncate_utf8(value, article::ARTICLE_TEXT_LIMIT)
}

/// 插入或替换一条条目的全部索引数据。
struct ItemInserter<'a> {
    conn: &'a Connection,
}

impl<'a> ItemInserter<'a> {
    fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    /// `body` 为 `Some` 时同步重写正文副表的这一行（凭正文的更新/新捕获）；
    /// 为 `None` 时不碰副表，缺失行由后台回填补齐。
    fn insert(
        &mut self,
        item: &ItemJson,
        trashed: bool,
        article_text: &str,
        body: Option<&str>,
    ) -> Result<()> {
        let added_at = rfc3339_to_ms(&item.added_at)
            .ok_or_else(|| CoreError::Corrupt(format!("条目 {} 的 added_at 无效", item.id)))?;
        let deleted_at = match item.deleted_at.as_deref() {
            Some(value) => rfc3339_to_ms(value),
            None => None,
        }
        .or(if trashed { Some(now_ms()) } else { None });
        let tags = normalize_tags(&item.tags);
        let palette = item.palette.join(" ");
        let search = combined_search(item, article_text);
        let source_url_norm = article::normalize_url(item.source_url.as_deref());

        let has_cover = item
            .cover
            .as_deref()
            .map(|c| !c.trim().is_empty())
            .unwrap_or(false) as i64;
        let video_file = effective_video_file(item);
        let duration_ms = effective_duration_ms(item) as i64;
        let platform = effective_platform(item);

        self.conn
            .execute("DELETE FROM items WHERE id=?1", params![item.id])?;
        self.conn.execute(
            "INSERT INTO items(
                id, title, note, ext, width, height, bytes, added_at, favorite,
                status, kind, deleted_at, sha256, original_filename, source_path,
                source_url, source_url_norm, author, excerpt, reading_min,
                read, highlight_count, has_cover, palette, search, article_text, duration_ms,
                site_icon, platform, video_file, quiet_path, expected_bytes, rating, published_at,
                palette_version, is_live_photo, live_photo_video
             ) VALUES(
                ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32,?33,?34,?35,?36,?37
             )",
            params![
                item.id,
                item.title,
                item.note,
                item.ext.to_lowercase(),
                item.width,
                item.height,
                item.bytes as i64,
                added_at,
                item.favorite as i64,
                item.status.as_json(),
                item.kind.as_json(),
                deleted_at,
                item.sha256.to_lowercase(),
                item.original_filename,
                item.source_path,
                item.source_url,
                source_url_norm,
                item.author,
                item.excerpt,
                item.reading_min as i64,
                item.read as i64,
                item.highlights.len() as i64,
                has_cover,
                palette,
                search,
                truncate_text(article_text),
                duration_ms,
                item.site_icon,
                platform,
                video_file,
                item.quiet_doc.as_ref().map(|q| q.path.as_str()).unwrap_or(""),
                item.expected_bytes.unwrap_or(0) as i64,
                item.rating.min(5) as i64,
                item.published_at,
                item.palette_version as i64,
                item.is_live_photo as i64,
                item.live_photo_video,
            ],
        )?;
        self.conn
            .execute("DELETE FROM item_tags WHERE item_id=?1", params![item.id])?;
        for tag in &tags {
            insert_tag(self.conn, &item.id, tag)?;
        }
        self.conn.execute(
            "DELETE FROM item_folders WHERE item_id=?1",
            params![item.id],
        )?;
        for folder in &item.folders {
            insert_folder(self.conn, &item.id, folder)?;
        }
        replace_item_colors(self.conn, &item.id, &item.palette)?;
        replace_item_sources(self.conn, &item.id, &item.sources)?;
        self.conn
            .execute("DELETE FROM items_fts WHERE id=?1", params![item.id])?;
        insert_fts(self.conn, &item.id, &search)?;
        if let Some(body) = body {
            refresh_body_row(self.conn, &item.id, body)?;
        }
        Ok(())
    }
}

fn scope_clause(scope: Option<ScopeFilter>, alias: &str) -> String {
    match scope {
        // 「全部」横跨两个空间：图片、文章与视频都算。
        None => format!("{alias}.kind IN ('image','article','video')"),
        // 图库空间：全部图片 + 本地导入的视频（如 Apple 照片 / 本地文件夹复制进来的
        // 视频）；带来源页的网页视频剪藏仍只属于剪藏空间。
        Some(ScopeFilter::Gallery) => format!(
            "({alias}.kind = 'image' OR ({alias}.kind = 'video' AND {alias}.source_url_norm = ''))"
        ),
        // 网页剪藏空间：文章与视频剪藏；视频默认只在这里出现。
        Some(ScopeFilter::Clips) => format!("{alias}.kind IN ('article','video')"),
    }
}

fn placeholders(count: usize) -> String {
    std::iter::repeat_n("?", count)
        .collect::<Vec<_>>()
        .join(",")
}

fn scanned_article_data(item: &ItemJson, dir: &Path) -> (Option<String>, Vec<ArticleImageSlot>) {
    if item.kind != ItemKind::Article {
        return (None, Vec::new());
    }
    match std::fs::read_to_string(dir.join("files").join("content.md")) {
        Ok(markdown) => {
            let markdown = article::scrub_share_token_urls_in_text(&markdown);
            (
                Some(article::index_text(&markdown)),
                article_image_slots(item, Some(&markdown)),
            )
        }
        Err(_) => (None, article_image_slots(item, None)),
    }
}

fn escape_like(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// 1–2 字短词的正文摘要：以首个命中为中心取 ±`WINDOW` 字符窗口，
/// 窗口内每个命中词用 `\u{1}`…`\u{2}` 标记（与 FTS `snippet()` 输出同一约定）。
pub(crate) fn short_body_snippet(text: &str, tokens: &[&String]) -> String {
    const WINDOW: usize = 24;
    let lower = text.to_lowercase();
    // 忽略大小写的匹配需要同字节长度视图；长度不一致（罕见 Unicode 折叠）时退回原文。
    let hay = if lower.len() == text.len() {
        lower.as_str()
    } else {
        text
    };
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for token in tokens {
        let needle = token.to_lowercase();
        if needle.is_empty() {
            continue;
        }
        let mut start = 0usize;
        while let Some(pos) = hay[start..].find(&needle) {
            let begin = start + pos;
            let end = begin + needle.len();
            spans.push((begin, end));
            start = end;
        }
    }
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (b, e) in spans {
        match merged.last_mut() {
            Some((_, pe)) if b <= *pe => *pe = (*pe).max(e),
            _ => merged.push((b, e)),
        }
    }
    let Some(&first) = merged.first() else {
        return text.chars().take(WINDOW * 2).collect();
    };
    // 以字符数（不是字节数）控制窗口，避免中文摘要被截得只剩几个字。
    let head_chars = text[..first.0].chars().count();
    let take_back = head_chars.min(WINDOW);
    let win_start = if take_back == 0 {
        first.0
    } else {
        text[..first.0]
            .char_indices()
            .rev()
            .nth(take_back - 1)
            .map(|(ix, _)| ix)
            .unwrap_or(0)
    };
    let tail = &text[first.1..];
    let win_end = first.1
        + tail
            .char_indices()
            .nth(WINDOW)
            .map(|(ix, _)| ix)
            .unwrap_or(tail.len());
    let mut out = String::new();
    if win_start > 0 {
        out.push('…');
    }
    let mut cursor = win_start;
    for (b, e) in merged
        .iter()
        .copied()
        .filter(|(b, e)| *b < win_end && *e > win_start)
    {
        let b = b.max(win_start);
        let e = e.min(win_end);
        if cursor < b {
            out.push_str(&text[cursor..b]);
        }
        out.push('\u{1}');
        out.push_str(&text[b..e]);
        out.push('\u{2}');
        cursor = e;
    }
    if cursor < win_end {
        out.push_str(&text[cursor..win_end]);
    }
    if win_end < text.len() {
        out.push('…');
    }
    out
}

/// 扫描库根与回收站；坏条目计入失败数但不阻断。
pub(crate) fn scan(root: &Path) -> ScanOutcome {
    let mut items = Vec::new();
    let mut failed = 0usize;
    let mut files = Vec::new();

    for (dir, trashed) in item_directories(root) {
        let file = match item_schema_file(root, &dir) {
            Ok(Some(file)) => file,
            Ok(None) => continue,
            Err(_) => {
                failed += 1;
                continue;
            }
        };
        match read_item_json(&dir) {
            Ok(item) => {
                files.push(file);
                let (article_text, clip_slots) = scanned_article_data(&item, &dir);
                items.push(ScannedItem { item, dir: dir.clone(), trashed, article_text, clip_slots });
            }
            Err(_) => failed += 1,
        }
    }
    ScanOutcome { items, failed, files }
}

fn item_directories(root: &Path) -> Vec<(PathBuf, bool)> {
    let mut dirs = Vec::new();
    let mut walk = WalkDir::new(root)
        .max_depth(4)
        .into_iter()
        .filter_entry(|entry| {
            let n = entry.file_name();
            n != ".fullfold" && n != ".tuxia"
        });
    while let Some(entry) = walk.next() {
        if let Ok(entry) = entry
            && entry.file_type().is_dir()
            && entry.file_name().to_string_lossy().starts_with("cap_")
        {
            walk.skip_current_dir();
            dirs.push((entry.into_path(), false));
        }
    }

    let trash = crate::util::meta_dir(root).join("trash");
    if let Ok(entries) = std::fs::read_dir(&trash) {
        for entry in entries.flatten() {
            let dir = entry.path();
            if dir.is_dir() {
                dirs.push((dir, true));
            }
        }
    }

    dirs
}

fn item_schema_file(root: &Path, dir: &Path) -> std::io::Result<Option<ItemSchemaFile>> {
    let path = dir.join("item.json");
    let file = match std::fs::metadata(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !file.is_file() {
        return Ok(None);
    }
    let unix_nanos = |meta: std::fs::Metadata| {
        meta.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|time| time.as_nanos())
    };
    let size = file.len();
    let modified = unix_nanos(file).unwrap_or_default();
    let directory_modified = std::fs::metadata(dir).ok().and_then(unix_nanos).unwrap_or_default();
    let relative = path.strip_prefix(root).map_err(std::io::Error::other)?;
    let item_id = dir.file_name().ok_or_else(|| std::io::Error::other("条目目录缺少名称"))?;
    Ok(Some(ItemSchemaFile {
        path: relative.to_string_lossy().into_owned(),
        item_id: item_id.to_string_lossy().into_owned(),
        stamp: format!("{size}:{modified}:{directory_modified}"),
    }))
}

fn record_item_schema_file(conn: &Connection, file: &ItemSchemaFile) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO item_schema_files(path, item_id, stamp) VALUES(?1, ?2, ?3)",
        params![file.path, file.item_id, file.stamp],
    )?;
    Ok(())
}

impl From<rusqlite::Error> for CoreError {
    fn from(error: rusqlite::Error) -> Self {
        CoreError::Corrupt(format!("索引错误：{error}"))
    }
}

#[cfg(test)]
mod translation_cache_tests {
    use super::*;

    fn key() -> TranslationKey {
        TranslationKey {
            clip_id: "clip-1".to_string(),
            content_hash: "hash-1".to_string(),
            target_lang: "zh-CN".to_string(),
            engine_key: "free".to_string(),
        }
    }

    fn row(id: &str, text: &str) -> TranslationRecord {
        TranslationRecord {
            item_kind: "block".to_string(),
            item_id: id.to_string(),
            source_hash: format!("src-{id}"),
            source_text: "source text".to_string(),
            translated_text: text.to_string(),
        }
    }

    #[test]
    fn translation_cache_prunes_oldest_rows_over_cap() {
        let index = Index::in_memory().unwrap();
        let rows: Vec<TranslationRecord> =
            (0..5).map(|i| row(&format!("b{i}"), "译文")).collect();
        index.translations_save(&key(), &rows).unwrap();
        index.prune_translations_to(3, 1024 * 1024).unwrap();
        let mut stmt = index
            .conn
            .prepare("SELECT item_id FROM translations ORDER BY item_id")
            .unwrap();
        let ids: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(ids, vec!["b2", "b3", "b4"]);
    }

    #[test]
    fn translation_cache_rejects_legacy_schema_and_export_filters_old_rows() {
        use crate::translate::{current_source_hash_prefix, versioned_source_hash};
        let index = Index::in_memory().unwrap();
        let mut rows = vec![
            TranslationRecord {
                item_kind: "block".into(),
                item_id: "b0".into(),
                source_hash: versioned_source_hash("Hello world."),
                source_text: "Hello world.".into(),
                translated_text: "你好世界。".into(),
            },
            TranslationRecord {
                item_kind: "title".into(),
                item_id: "__title__".into(),
                source_hash: versioned_source_hash("My Title"),
                source_text: "My Title".into(),
                translated_text: "我的标题".into(),
            },
        ];
        index.translations_save(&key(), &rows).unwrap();
        // 手工插入旧版本 schema 行（同一 content_hash/主键命名空间）。
        index
            .conn
            .execute(
                "INSERT INTO translations
                    (clip_id, content_hash, target_lang, engine_key, item_kind, item_id,
                     source_hash, source_text, translated_text, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 'block', 'b1', 'legacy-sha', 'Old source', '旧译文', 1)",
                params![
                    key().clip_id,
                    key().content_hash,
                    key().target_lang,
                    key().engine_key
                ],
            )
            .unwrap();
        let loaded = index.translations_load(&key()).unwrap();
        assert_eq!(loaded.len(), 2, "only current schema rows are loaded: {loaded:?}");
        assert!(loaded.iter().all(|r| r.source_hash.starts_with(&current_source_hash_prefix())));
        assert!(loaded.iter().all(|r| r.item_id != "b1"));
        // source_hash 失配的当前 schema 行由管线层拒绝（record_matches_source 单测覆盖）；此处验证导出过滤旧行。
        let export = index.translations_for_export("clip-1", "hash-1", "zh-CN").unwrap();
        assert_eq!(export.get("b0").map(String::as_str), Some("你好世界。"));
        assert!(!export.contains_key("b1"));
        let titles = index.translation_titles("zh-CN", "free").unwrap();
        assert_eq!(titles.get("clip-1").map(String::as_str), Some("我的标题"));
        // 不受旧行影响；清空后全部消失。
        rows.clear();
        let _ = rows;
    }

    #[test]
    fn translation_cache_prunes_over_byte_cap() {
        let index = Index::in_memory().unwrap();
        let big = "译".repeat(200);
        let rows: Vec<TranslationRecord> =
            (0..4).map(|i| row(&format!("b{i}"), &big)).collect();
        index.translations_save(&key(), &rows).unwrap();
        let max_bytes = 1200;
        index.prune_translations_to(100, max_bytes).unwrap();
        let (count, usage): (i64, i64) = index
            .conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(LENGTH(CAST(source_text AS BLOB)) + LENGTH(CAST(translated_text AS BLOB))), 0) FROM translations",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(count >= 1 && count < 4, "count={count}");
        assert!(usage <= max_bytes, "usage={usage}");
    }
}
