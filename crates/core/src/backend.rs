//! `Backend` 实现：图库打开/重建、导入、检索、编辑、回收站、缩略图。

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, UNIX_EPOCH};

use image::ImageFormat;
use sha2::{Digest, Sha256};
use url::Url;

use crate::api::{
    ArticleDoc, Backend, CaptureImage, CaptureKind, CapturePayload, CaptureReport,
    CaptureVideoMeta, CoreError, Counts, Exif, Filter, Folder, FolderId, ImportProgress,
    ImportReport, ImportSource, Item, ItemId, ItemKind, ItemStatus, LibraryInfo, Page, Patch,
    QuietExport, QuietMarkdownExport, Result, ScopeFilter, Sort, TagCount,
};
use crate::article;
use crate::capture;
use crate::index::{self, Index, IndexedRow};
use crate::meta;
use crate::model::{
    FolderRecord, ItemJson, LibraryJson, canonical_dir, read_item_json, read_library,
    set_deleted_at, write_item_json, write_library,
};
use crate::palette;
use crate::thumb;
use crate::video;
use crate::util::{
    LEGACY_TMP_DIR, STAGING_DIR, atomic_write, hex_lower, item_dir, meta_dir, move_dir,
    ms_to_rfc3339, mtime_ms, new_id, normalize_tags, now_ms, rename_or_copy_file,
};

/// Fullfold 核心库实例。
pub struct Fullfold {
    root: PathBuf,
    meta_dir: PathBuf,
    library_path: PathBuf,
    library_id: String,
    library_name: String,
    library: RwLock<LibraryJson>,
    index: Mutex<Index>,
    write_lock: Mutex<()>,
}

impl Fullfold {
    /// 打开库；库不存在时以该文件夹为根新建。
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        Self::open_named(root, None)
    }

    /// 打开库；仅新建时使用 `name`。
    pub fn open_named(root: impl AsRef<Path>, name: Option<&str>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        let meta = meta_dir(&root);
        fs::create_dir_all(meta.join("cache").join("thumbs"))?;
        fs::create_dir_all(meta.join("trash"))?;
        // 旧版暂存目录 `tmp` 会被 iCloud 排除出同步并导致 rename 失败，直接移除。
        let _ = fs::remove_dir_all(meta.join(LEGACY_TMP_DIR));
        let staging_dir = meta.join(STAGING_DIR);
        fs::create_dir_all(&staging_dir)?;
        // 清理上次意外崩溃遗留的孤儿暂存目录。
        if let Ok(entries) = fs::read_dir(&staging_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    let _ = fs::remove_dir_all(&p);
                } else {
                    let _ = fs::remove_file(&p);
                }
            }
        }

        let library_path = meta.join("library.json");
        let library = if library_path.is_file() {
            read_library(&library_path)?
        } else {
            let library = LibraryJson::new(&root, name.map(ToOwned::to_owned));
            write_library(&library_path, &library)?;
            library
        };

        let (mut index, existed) = Index::open(&meta.join("index.db"))?;
        let needs_rebuild = !existed || index.is_dirty()?;
        if needs_rebuild {
            let scanned = index::scan(&root);
            index.rebuild(&scanned.items, &mut |_, _, _| {})?;
        }

        Ok(Self {
            root,
            meta_dir: meta,
            library_path,
            library_id: library.id.clone(),
            library_name: library.name.clone(),
            library: RwLock::new(library),
            index: Mutex::new(index),
            write_lock: Mutex::new(()),
        })
    }

    /// 库根目录。
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn db(&self) -> Result<MutexGuard<'_, Index>> {
        self.index
            .lock()
            .map_err(|_| CoreError::Locked("索引锁被污染".to_string()))
    }

    fn write_guard(&self) -> Result<MutexGuard<'_, ()>> {
        self.write_lock
            .lock()
            .map_err(|_| CoreError::Locked("写锁被污染".to_string()))
    }

    fn lib(&self) -> Result<RwLockReadGuard<'_, LibraryJson>> {
        self.library
            .read()
            .map_err(|_| CoreError::Locked("库元数据锁被污染".to_string()))
    }

    fn lib_mut(&self) -> Result<RwLockWriteGuard<'_, LibraryJson>> {
        self.library
            .write()
            .map_err(|_| CoreError::Locked("库元数据锁被污染".to_string()))
    }

    fn locate(&self, id: &str) -> Result<Located> {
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

    fn patch_one(&self, id: &str, patch: &Patch, library: &LibraryJson) -> Result<Item> {
        let located = self.locate(id)?;
        let mut item = read_item_json(&located.dir)?;
        apply_patch(&mut item, patch, library)?;
        let was_dirty = self.mark_dirty()?;
        write_item_json(&located.dir, &item)?;
        self.db()?.update_fields(&item, located.trashed)?;
        self.finish_mutation(was_dirty)?;
        item.to_item()
    }

    /// 改动真相源前先标记索引为「重建中」；返回此前是否已脏。
    ///
    /// 中途崩溃则下次打开自动重建；本来已脏时不擅自清掉标记。
    fn mark_dirty(&self) -> Result<bool> {
        let db = self.db()?;
        let was_dirty = db.is_dirty()?;
        db.set_dirty(true)?;
        Ok(was_dirty)
    }

    fn mark_clean(&self) -> Result<()> {
        self.db()?.set_dirty(false)
    }

    fn finish_mutation(&self, was_dirty: bool) -> Result<()> {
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

    /// 过滤并去重捕获载荷里的目标文件夹 ID，忽略不存在的 ID 防止破坏捕获流程。
    fn valid_capture_folders(&self, folders: &[FolderId]) -> Result<Vec<FolderId>> {
        if folders.is_empty() {
            return Ok(Vec::new());
        }
        let library = self.lib()?;
        let mut out = Vec::new();
        for id in folders {
            if library.folder(id).is_some() && !out.contains(id) {
                out.push(id.clone());
            }
        }
        Ok(out)
    }
}

struct Located {
    dir: PathBuf,
    trashed: bool,
    row: IndexedRow,
}

impl Backend for Fullfold {
    fn info(&self) -> LibraryInfo {
        LibraryInfo {
            root: self.root.clone(),
            id: self.library_id.clone(),
            name: self.library_name.clone(),
        }
    }

    fn counts(&self) -> Result<Counts> {
        self.counts_for(None)
    }

    fn counts_for(&self, scope: Option<ScopeFilter>) -> Result<Counts> {
        self.db()?.counts_for(scope)
    }

    fn query(&self, filter: &Filter, sort: Sort, offset: usize, limit: usize) -> Result<Page> {
        let library = self.lib()?;
        self.db()?.query(filter, sort, offset, limit, &library)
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
        let Some(original) = source_image(&located.dir) else {
            return Ok(empty_exif());
        };
        Ok(meta::read_exif(&original))
    }

    fn import(
        &self,
        sources: Vec<ImportSource>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<ImportReport> {
        let _guard = self.write_guard()?;
        let mut work: Vec<Work> = Vec::new();
        let mut failed: Vec<(String, String)> = Vec::new();

        for source in sources {
            match source {
                ImportSource::Paths(paths) => {
                    for path in paths {
                        if path.is_dir() {
                            collect_dir(&path, &mut work);
                        } else if path.is_file() {
                            work.push(Work::File(path));
                        } else {
                            failed.push((path.display().to_string(), "路径不存在".to_string()));
                        }
                    }
                }
                ImportSource::Bytes { bytes, filename } => {
                    work.push(Work::Bytes { bytes, filename });
                }
            }
        }

        let total = work.len();
        let mut imported = 0usize;
        let mut imported_ids: Vec<ItemId> = Vec::new();
        let mut duplicates = 0usize;
        let was_dirty = self.mark_dirty()?;

        for (index, work) in work.into_iter().enumerate() {
            let name = work.name();
            match self.import_one(work) {
                Ok(ImportOutcome::Imported(id)) => {
                    imported += 1;
                    imported_ids.push(id);
                }
                Ok(ImportOutcome::Duplicate) => duplicates += 1,
                Err(error) => failed.push((name.clone(), reason(&error))),
            }
            progress(ImportProgress {
                done: index + 1,
                total,
                current: name,
                duplicates,
                failed: failed.len(),
            });
        }

        self.finish_mutation(was_dirty)?;
        Ok(ImportReport {
            imported,
            imported_ids,
            duplicates,
            failed,
        })
    }

    fn save_capture(
        &self,
        payload: &CapturePayload,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport> {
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
            // 先查重，命中则零下载直接返回。
            let source_url_norm = article::normalize_url(Some(payload.source.url.trim()));
            let markdown_sha = hex_lower(&Sha256::digest(article.markdown.as_bytes()));
            if self
                .db()?
                .find_article_duplicate(&source_url_norm, &markdown_sha)?
                .is_some()
            {
                let title = {
                    let from_source = payload.source.title.trim();
                    if from_source.is_empty() {
                        article::first_heading(&article.markdown)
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
                    ..Default::default()
                });
            }
        }

        // 在拿到 write_guard 之前完成所有图片解码/下载，不阻塞其他读写操作。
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

        let _guard = self.write_guard()?;
        let was_dirty = self.mark_dirty()?;
        let result = match payload.kind {
            CaptureKind::Images => self.capture_images(payload, &resolved, progress),
            CaptureKind::Article => self.capture_article(payload, &resolved, progress),
        };
        let _ = self.finish_mutation(was_dirty);
        result
    }

    fn save_captured_video(
        &self,
        meta: &CaptureVideoMeta,
        temp_path: &Path,
    ) -> Result<CaptureReport> {
        let result = self.save_captured_video_inner(meta, temp_path);
        // 成功时临时文件已被移入条目目录；重复或失败时在这里删掉，保证不残留。
        let _ = fs::remove_file(temp_path);
        result
    }

    fn attach_video_to_article(
        &self,
        article_id: &ItemId,
        slot: Option<u32>,
        name: &str,
        temp_path: &Path,
    ) -> Result<CaptureReport> {
        let staging = self.meta_dir.join(STAGING_DIR).join(new_id("attach"));
        let result =
            self.attach_video_to_article_inner(article_id, slot, name, temp_path, &staging);
        // 成功时视频已移入文章目录；重复或失败时在这里清掉临时文件与暂存目录。
        let _ = fs::remove_file(temp_path);
        let _ = fs::remove_dir_all(&staging);
        result
    }

    fn article(&self, id: &ItemId) -> Result<ArticleDoc> {
        let located = self.locate(id)?;
        let item = read_item_json(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Err(CoreError::Unsupported(format!("条目 {id} 不是文章")));
        }
        let markdown = located.dir.join("files").join("content.md");
        if !markdown.is_file() {
            return Err(CoreError::Corrupt(format!("文章 {id} 缺少正文文件")));
        }
        let html = located.dir.join("files").join("snapshot.html");
        let content = fs::read_to_string(&markdown)?;
        Ok(ArticleDoc {
            markdown_path: markdown,
            // 没有快照文件就是 None：桌面端会自动落回纯净阅读，而不是把 Markdown 当网页快照。
            html_path: html.is_file().then_some(html),
            text: article::plain_text(&content),
        })
    }

    fn export_quiet(&self, id: &ItemId) -> Result<QuietExport> {
        let located = self.locate(id)?;
        let item = read_item_json(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Err(CoreError::Unsupported(format!("条目 {id} 不是文章")));
        }
        let markdown_path = located.dir.join("files").join("content.md");
        let markdown = fs::read_to_string(&markdown_path)?;
        let report = article::quiet_export_report(
            &located.dir,
            &item.title,
            &markdown,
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
        let item = read_item_json(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Err(CoreError::Unsupported(format!("条目 {id} 不是文章")));
        }
        let markdown_path = located.dir.join("files").join("content.md");
        let markdown = fs::read_to_string(&markdown_path)?;
        let empty: Vec<crate::api::Highlight> = Vec::new();
        let highlights = if include_highlights {
            &item.highlights
        } else {
            &empty
        };
        let report = article::quiet_export_report(
            &located.dir,
            &item.title,
            &markdown,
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
        let item = read_item_json(&located.dir)?;
        let (markdown, assets) = if item.kind == ItemKind::Article {
            let markdown_path = located.dir.join("files").join("content.md");
            let markdown = fs::read_to_string(&markdown_path)?;
            article::quiet_markdown_article(
                &located.dir,
                &item.title,
                &markdown,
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
            let orig = original_file(&located.dir)
                .ok_or_else(|| CoreError::Corrupt(format!("条目 {id} 缺少原图")))?;
            article::quiet_markdown_image(
                &orig,
                &item.title,
                &item.note,
                item.source_url.as_deref(),
            )
        };
        Ok(QuietMarkdownExport {
            title: item.title,
            markdown,
            assets,
        })
    }

    fn find_by_source_url(&self, url: &str) -> Result<Option<ItemId>> {
        let norm = article::normalize_url(Some(url));
        self.db()?.find_by_source_url(&norm)
    }

    fn patch(&self, id: &ItemId, patch: &Patch) -> Result<Item> {
        let _guard = self.write_guard()?;
        let library = self.lib()?;
        self.patch_one(id, patch, &library)
    }

    fn patch_many(&self, ids: &[ItemId], patch: &Patch) -> Result<()> {
        let _guard = self.write_guard()?;
        let library = self.lib()?;
        for id in ids {
            self.patch_one(id, patch, &library)?;
        }
        Ok(())
    }

    fn trash(&self, ids: &[ItemId]) -> Result<()> {
        let _guard = self.write_guard()?;
        let trash = self.meta_dir.join("trash");
        fs::create_dir_all(&trash)?;
        for id in ids {
            let located = self.locate(id)?;
            if located.trashed {
                continue;
            }
            let mut item = read_item_json(&located.dir)?;
            set_deleted_at(&mut item, Some(now_ms()));
            let was_dirty = self.mark_dirty()?;
            write_item_json(&located.dir, &item)?;
            self.db()?.upsert(&item, true, None)?;
            let target = trash.join(id);
            if target.exists() {
                return Err(CoreError::Corrupt(format!(
                    "回收站已有同 ID 目录：{}",
                    target.display()
                )));
            }
            if let Err(error) = fs::rename(&located.dir, &target) {
                return Err(CoreError::Io(error));
            }
            self.finish_mutation(was_dirty)?;
        }
        Ok(())
    }

    fn restore(&self, ids: &[ItemId]) -> Result<()> {
        let _guard = self.write_guard()?;
        for id in ids {
            let located = self.locate(id)?;
            if !located.trashed {
                continue;
            }
            let mut item = read_item_json(&located.dir)?;
            set_deleted_at(&mut item, None);
            let was_dirty = self.mark_dirty()?;
            write_item_json(&located.dir, &item)?;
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
                fs::rename(&located.dir, &target)?;
            }
            self.db()?.upsert(&item, false, None)?;
            self.finish_mutation(was_dirty)?;
        }
        Ok(())
    }

    fn purge(&self, ids: &[ItemId]) -> Result<usize> {
        let _guard = self.write_guard()?;
        let was_dirty = self.mark_dirty()?;
        let trash = self.meta_dir.join("trash");
        let db = self.db()?;
        let mut removed = 0usize;
        for id in ids {
            let Some(row) = db.row(id)? else { continue };
            if row.deleted_at.is_none() {
                continue;
            }
            let canonical = item_dir(&self.root, row.added_at, id);
            if canonical.is_dir() {
                fs::remove_dir_all(&canonical)?;
            }
            let trashed = trash.join(id);
            if trashed.is_dir() {
                fs::remove_dir_all(&trashed)?;
            }
            db.delete(id)?;
            removed += 1;
        }
        drop(db);
        self.finish_mutation(was_dirty)?;
        Ok(removed)
    }

    fn empty_trash(&self) -> Result<usize> {
        let _guard = self.write_guard()?;
        let was_dirty = self.mark_dirty()?;
        let ids = self.db()?.trashed_ids()?;
        let trash = self.meta_dir.join("trash");
        let db = self.db()?;
        let mut removed = 0usize;
        for id in ids {
            let row = db.row(&id)?;
            let Some(row) = row else { continue };
            let canonical = item_dir(&self.root, row.added_at, &id);
            if canonical.is_dir() {
                fs::remove_dir_all(&canonical)?;
            }
            let trashed = trash.join(&id);
            if trashed.is_dir() {
                fs::remove_dir_all(&trashed)?;
            }
            db.delete(&id)?;
            removed += 1;
        }
        drop(db);
        self.finish_mutation(was_dirty)?;
        Ok(removed)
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
                });
            }
        }
        out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
        Ok(out)
    }

    fn create_tag(&self, name: &str, scope: ScopeFilter) -> Result<String> {
        let _guard = self.write_guard()?;
        let normalized = normalize_tags(&[name.trim_start_matches('#').to_string()])
            .into_iter()
            .next()
            .ok_or_else(|| CoreError::Unsupported("标签名不能为空".to_string()))?;
        let mut library = self.lib_mut()?;
        let mut next = library.clone();
        let list = next.tags_mut_for_scope(scope);
        if !list.contains(&normalized) {
            list.push(normalized.clone());
            list.sort();
            write_library(&self.library_path, &next)?;
            *library = next;
        }
        Ok(normalized)
    }

    fn delete_tag(&self, name: &str, scope: ScopeFilter) -> Result<()> {
        let _guard = self.write_guard()?;
        let normalized = normalize_tags(&[name.trim_start_matches('#').to_string()])
            .into_iter()
            .next()
            .unwrap_or_default();
        if normalized.is_empty() {
            return Ok(());
        }
        let mut library = self.lib_mut()?;
        let mut next = library.clone();
        let list = next.tags_mut_for_scope(scope);
        let had = list.iter().any(|t| t == &normalized);
        if had {
            list.retain(|t| t != &normalized);
            write_library(&self.library_path, &next)?;
            *library = next;
        }
        drop(library);

        let affected = self.db()?.item_ids_with_tag(&normalized, scope)?;
        if !affected.is_empty() {
            let was_dirty = self.mark_dirty()?;
            for item_id in affected {
                let located = self.locate(&item_id)?;
                let mut item = read_item_json(&located.dir)?;
                item.tags.retain(|t| t.to_lowercase() != normalized);
                write_item_json(&located.dir, &item)?;
                self.db()?.update_fields(&item, located.trashed)?;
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
        let _guard = self.write_guard()?;
        let name = valid_folder_name(name)?;
        let mut library = self.lib_mut()?;
        let effective_scope = if let Some(parent_id) = parent {
            let Some(p_rec) = library.folder(parent_id) else {
                return Err(CoreError::NotFound(format!("文件夹 {parent_id}")));
            };
            p_rec.scope
        } else {
            scope
        };
        let record = FolderRecord {
            id: new_id("fld"),
            name,
            parent: parent.cloned(),
            scope: effective_scope,
        };
        let mut next = library.clone();
        next.folders.push(record.clone());
        write_library(&self.library_path, &next)?;
        *library = next;
        Ok(Folder {
            id: record.id,
            name: record.name,
            parent: record.parent,
            item_count: 0,
        })
    }

    fn rename_folder(&self, id: &FolderId, name: &str) -> Result<Folder> {
        let _guard = self.write_guard()?;
        let name = valid_folder_name(name)?;
        let mut library = self.lib_mut()?;
        if library.folder(id).is_none() {
            return Err(CoreError::NotFound(format!("文件夹 {id}")));
        }
        let mut next = library.clone();
        let record = next.folder_mut(id).expect("刚刚确认文件夹存在");
        record.name = name;
        let record = record.clone();
        write_library(&self.library_path, &next)?;
        *library = next;
        drop(library);
        Ok(Folder {
            id: record.id,
            name: record.name,
            parent: record.parent,
            item_count: self.folder_count(id)?,
        })
    }

    fn delete_folder(&self, id: &FolderId) -> Result<()> {
        let _guard = self.write_guard()?;
        let mut library = self.lib_mut()?;
        if library.folder(id).is_none() {
            return Err(CoreError::NotFound(format!("文件夹 {id}")));
        }
        let ids = library.subtree_ids(id);
        let was_dirty = self.mark_dirty()?;

        // 先改真相源：把条目 JSON 里对这些文件夹的引用移除。
        let affected = self.db()?.item_ids_in_folders(&ids)?;
        for item_id in affected {
            let located = self.locate(&item_id)?;
            let mut item = read_item_json(&located.dir)?;
            item.folders.retain(|folder| !ids.contains(folder));
            write_item_json(&located.dir, &item)?;
            self.db()?.update_fields(&item, located.trashed)?;
        }

        let mut next = library.clone();
        next.folders.retain(|folder| !ids.contains(&folder.id));
        write_library(&self.library_path, &next)?;
        *library = next;
        drop(library);
        self.db()?.remove_folder_assignments(&ids)?;
        self.finish_mutation(was_dirty)?;
        Ok(())
    }

    fn move_folder(&self, id: &FolderId, new_parent: Option<&FolderId>) -> Result<Folder> {
        let _guard = self.write_guard()?;
        let mut library = self.lib_mut()?;
        if library.folder(id).is_none() {
            return Err(CoreError::NotFound(format!("文件夹 {id}")));
        }
        if let Some(parent) = new_parent {
            if parent == id {
                return Err(CoreError::Unsupported(
                    "不能把文件夹移到自己下面".to_string(),
                ));
            }
            if library.folder(parent).is_none() {
                return Err(CoreError::NotFound(format!("文件夹 {parent}")));
            }
            if library.is_descendant(parent, id) {
                return Err(CoreError::Unsupported(
                    "不能把文件夹移到自己的子文件夹下面".to_string(),
                ));
            }
        }
        let mut next = library.clone();
        let record = next.folder_mut(id).expect("刚刚确认文件夹存在");
        record.parent = new_parent.cloned();
        let record = record.clone();
        write_library(&self.library_path, &next)?;
        *library = next;
        drop(library);
        Ok(Folder {
            id: record.id,
            name: record.name,
            parent: record.parent,
            item_count: self.folder_count(id)?,
        })
    }

    fn thumbnail(&self, id: &ItemId, px: u32) -> Result<PathBuf> {
        let located = self.locate(id)?;
        let Some(original) = source_image(&located.dir) else {
            return Err(CoreError::Corrupt(format!("条目 {id} 缺少图片")));
        };
        let mtime = mtime_ms(&original);
        thumb::ensure(&self.root, &original, &located.row.sha256, mtime, px)
    }

    fn original_path(&self, id: &ItemId) -> Result<PathBuf> {
        let located = self.locate(id)?;
        let item = read_item_json(&located.dir)?;
        if item.kind == ItemKind::Video {
            // 播放、在资源管理器显示与复制都要视频文件本身，而不是封面帧。
            return original_file(&located.dir)
                .ok_or_else(|| CoreError::Corrupt(format!("条目 {id} 缺少视频文件")));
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

    fn rescan(&self, progress: &mut dyn FnMut(ImportProgress)) -> Result<()> {
        let _guard = self.write_guard()?;
        let scanned = index::scan(&self.root);
        let failed = scanned.failed;
        let mut db = self.db()?;
        let insert_failed = db.rebuild(&scanned.items, &mut |done, total, current| {
            progress(ImportProgress {
                done,
                total: total + failed,
                current: current.to_string(),
                duplicates: 0,
                failed,
            });
        })?;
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

enum Work {
    File(PathBuf),
    Bytes { bytes: Vec<u8>, filename: String },
}

impl Work {
    fn name(&self) -> String {
        match self {
            Work::File(path) => path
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
        }
    }
}

enum ImportOutcome {
    Imported(ItemId),
    Duplicate,
}

/// 视频条目除探测结果以外的字段；本地导入与网页抓取各自填好后交给 `finish_video_item`。
struct VideoDraft {
    title: String,
    original_filename: String,
    /// 原件扩展名，小写、不带点，限 `mp4` / `mov` / `m4v`。
    ext: String,
    sha256: String,
    bytes: u64,
    source_path: Option<String>,
    source_url: Option<String>,
    tags: Vec<String>,
    folders: Vec<FolderId>,
    note: String,
    read: bool,
}

impl Fullfold {
    /// 导入本地视频：流式计算哈希、复制原件、生成封面帧，不把整段视频读进内存。
    fn import_video(&self, path: &Path, ext: String) -> Result<ImportOutcome> {
        let (sha256, bytes) = sha256_file(path)?;
        if bytes == 0 {
            return Err(CoreError::Unsupported("文件为空".to_string()));
        }
        if self.db()?.find_by_sha(&sha256)?.is_some() {
            return Ok(ImportOutcome::Duplicate);
        }
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("未命名")
            .to_string();
        let source_mtime = mtime_ms(path);
        let draft = VideoDraft {
            title: title_from(&filename, "未命名"),
            original_filename: filename,
            ext,
            sha256,
            bytes,
            source_path: Some(path.display().to_string()),
            source_url: None,
            tags: Vec::new(),
            folders: Vec::new(),
            note: String::new(),
            read: true,
        };
        let id = self.finish_video_item(draft, |original| {
            fs::copy(path, original)?;
            set_mtime(original, source_mtime);
            Ok(())
        })?;
        Ok(ImportOutcome::Imported(id))
    }

    /// 网页视频落库的主体；调用方负责删除残留的临时文件。
    fn save_captured_video_inner(
        &self,
        meta: &CaptureVideoMeta,
        temp_path: &Path,
    ) -> Result<CaptureReport> {
        // 哈希在拿写锁之前算完：1GB 级文件也不阻塞其他写操作。
        let (sha256, bytes) = sha256_file(temp_path)?;
        if bytes == 0 {
            return Err(CoreError::Unsupported("文件为空".to_string()));
        }

        let _guard = self.write_guard()?;
        let was_dirty = self.mark_dirty()?;
        let result = (|| -> Result<CaptureReport> {
            if self.db()?.find_by_sha(&sha256)?.is_some() {
                return Ok(CaptureReport {
                    duplicates: 1,
                    ..Default::default()
                });
            }
            let ext = captured_video_ext(&meta.content_type, &meta.video_url);
            let filename = url_filename(&meta.video_url).unwrap_or_else(|| format!("video.{ext}"));
            let title = clean_option(Some(meta.page_title.as_str()))
                .unwrap_or_else(|| title_from(&filename, "未命名"));
            let draft = VideoDraft {
                title,
                original_filename: filename,
                ext,
                sha256: sha256.clone(),
                bytes,
                source_path: None,
                source_url: clean_option(Some(meta.page_url.as_str())),
                tags: normalize_tags(&meta.tags),
                folders: self.valid_capture_folders(&meta.folders)?,
                note: meta.note.trim().to_string(),
                read: false,
            };
            let id = self.finish_video_item(draft, |original| {
                // 临时文件与 staging 同卷，正常只是一次 rename；跨卷时退回复制。
                rename_or_copy_file(temp_path, original)
            })?;
            Ok(CaptureReport {
                accepted: 1,
                items: vec![id],
                ..Default::default()
            })
        })();
        let _ = self.finish_mutation(was_dirty);
        result
    }

    /// 把网页视频附加进文章的主体；调用方负责删除临时文件与 `staging` 暂存目录。
    ///
    /// 关键守卫：只有文章**本来就有** `files/snapshot.html` 时才改写快照。
    /// X / 小红书 / B 站的文章按设计不保存快照，这里绝不能凭空创建 `snapshot.html`。
    fn attach_video_to_article_inner(
        &self,
        article_id: &ItemId,
        slot: Option<u32>,
        name: &str,
        temp_path: &Path,
        staging: &Path,
    ) -> Result<CaptureReport> {
        // 先确认目标是文章，再做耗时的哈希与探测。
        let _ = self.locate_article(article_id)?;
        let (sha256, bytes) = sha256_file(temp_path)?;
        if bytes == 0 {
            return Err(CoreError::Unsupported("文件为空".to_string()));
        }
        let name = article::sanitize_video_name(name);
        let name_ext = file_ext(Path::new(&name));
        let ext = if video::is_video_ext(&name_ext) {
            name_ext
        } else {
            "mp4".to_string()
        };
        // 探测在拿写锁之前做完；两端都按扩展名识别容器，先放成 `video.<ext>`。
        fs::create_dir_all(staging)?;
        let staged = staging.join(format!("video.{ext}"));
        rename_or_copy_file(temp_path, &staged)?;
        video::probe(&staged)?;

        let _guard = self.write_guard()?;
        let was_dirty = self.mark_dirty()?;
        let result = (|| -> Result<CaptureReport> {
            let (located, item) = self.locate_article(article_id)?;
            let page_url = item.source_url.clone().unwrap_or_default();
            let rel = format!("{}{}.{ext}", article::VIDEO_DIR_PREFIX, &sha256[..8]);
            let files = located.dir.join("files");
            let markdown_path = files.join("content.md");
            let html_path = files.join("snapshot.html");
            let markdown = fs::read_to_string(&markdown_path)?;

            let video_path = located.dir.join(&rel);
            let file_exists = video_path.is_file();
            let already_linked = article::markdown_has_video(&markdown, &page_url, &rel);
            let fills_placeholder = slot.is_some_and(|slot| {
                article::markdown_slot_is_placeholder(&markdown, &page_url, slot)
            });
            let is_duplicate = file_exists && already_linked && !fills_placeholder;
            if is_duplicate {
                return Ok(CaptureReport {
                    duplicates: 1,
                    ..Default::default()
                });
            }

            if !file_exists {
                if let Some(parent) = video_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                rename_or_copy_file(&staged, &video_path)?;
            }
            let new_markdown =
                article::attach_video_markdown(&markdown, &page_url, slot, &name, &rel);
            atomic_write(&markdown_path, new_markdown.as_bytes())?;
            // 没有快照的文章（X / 专栏）只改正文，绝不创建或改动 snapshot.html。
            if html_path.is_file() {
                // 读失败必须报错：绝不能拿空串覆盖用户已有的快照。
                let html = fs::read_to_string(&html_path)?;
                let new_html = article::attach_video_html(&html, &page_url, slot, &name, &rel);
                atomic_write(&html_path, new_html.as_bytes())?;
            }
            let index_text = article::index_text(&new_markdown);
            self.db()?
                .upsert(&item, located.trashed, Some(&index_text))?;
            Ok(CaptureReport {
                accepted: 1,
                items: vec![article_id.clone()],
                ..Default::default()
            })
        })();
        let _ = self.finish_mutation(was_dirty);
        result
    }

    /// 定位文章条目；不存在或不是文章都返回 `CoreError::NotFound`。
    fn locate_article(&self, id: &str) -> Result<(Located, ItemJson)> {
        let located = self.locate(id)?;
        let item = read_item_json(&located.dir)?;
        if item.kind != ItemKind::Article {
            return Err(CoreError::NotFound(format!("文章 {id}")));
        }
        Ok((located, item))
    }

    /// 完成一个视频条目：放置原件 → 探测尺寸/时长/封面 → 写 `poster.jpg`、`item.json`
    /// → 移入最终目录 → 写索引。任一步失败都清理 staging 与半成品目录。
    fn finish_video_item(
        &self,
        draft: VideoDraft,
        place_original: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<ItemId> {
        let added_at = now_ms();
        let id = new_id("cap");
        let staging = self.meta_dir.join(STAGING_DIR).join(&id);
        let final_dir = item_dir(&self.root, added_at, &id);

        let mut moved = false;
        let result = (|| -> Result<()> {
            let files = staging.join("files");
            fs::create_dir_all(&files)?;
            let original = files.join(format!("original.{}", draft.ext));
            place_original(&original)?;

            let probe = video::probe(&original)?;
            let palette = palette::extract(&probe.poster);
            let poster_jpeg = encode_poster(&probe.poster)?;
            atomic_write(&files.join(VIDEO_POSTER), &poster_jpeg)?;

            let item = ItemJson {
                schema_version: crate::model::VIDEO_ITEM_SCHEMA_VERSION,
                id: id.clone(),
                title: draft.title,
                note: draft.note,
                tags: draft.tags,
                folders: draft.folders,
                favorite: false,
                kind: ItemKind::Video,
                status: ItemStatus::Inbox,
                added_at: ms_to_rfc3339(added_at),
                original_filename: draft.original_filename,
                ext: draft.ext,
                bytes: draft.bytes,
                width: probe.width,
                height: probe.height,
                sha256: draft.sha256,
                palette,
                source_path: draft.source_path,
                source_url: draft.source_url,
                author: None,
                published_at: None,
                excerpt: None,
                reading_min: 0,
                duration_ms: probe.duration_ms,
                cover: None,
                read: draft.read,
                read_progress: 0.0,
                highlights: Vec::new(),
                failed_images: Vec::new(),
                deleted_at: None,
            };
            write_item_json(&staging, &item)?;
            if let Some(parent) = final_dir.parent() {
                fs::create_dir_all(parent)?;
            }
            if final_dir.exists() {
                return Err(CoreError::Locked(format!(
                    "条目目录已存在：{}",
                    final_dir.display()
                )));
            }
            move_dir(&staging, &final_dir)?;
            moved = true;
            self.db()?.upsert(&item, false, None)?;
            Ok(())
        })();

        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
            if moved {
                let _ = fs::remove_dir_all(&final_dir);
            }
        }
        result?;
        Ok(id)
    }

    fn import_one(&self, work: Work) -> Result<ImportOutcome> {
        if let Work::File(path) = &work {
            let ext = file_ext(path);
            if video::is_video_ext(&ext) {
                return self.import_video(path, ext);
            }
            if video::is_unsupported_video_ext(&ext) {
                return Err(CoreError::Unsupported(format!(
                    "暂不支持 {ext} 视频，仅支持 mp4 / mov / m4v"
                )));
            }
        }
        let (bytes, filename, source_path, source_mtime) = match work {
            Work::File(path) => {
                let bytes = fs::read(&path)?;
                let filename = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("未命名")
                    .to_string();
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
        };

        if bytes.is_empty() {
            return Err(CoreError::Unsupported("文件为空".to_string()));
        }

        let sha256 = hex_lower(&Sha256::digest(&bytes));
        if self.db()?.find_by_sha(&sha256)?.is_some() {
            return Ok(ImportOutcome::Duplicate);
        }

        let format = image::guess_format(&bytes).map_err(|_| {
            CoreError::Unsupported("无法识别图片格式（RAW / HEIC 等暂不支持）".to_string())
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
        drop(image);

        let title = title_from(&filename, "未命名");
        let added_at = now_ms();
        let id = new_id("cap");
        let staging = self.meta_dir.join(STAGING_DIR).join(&id);
        let final_dir = item_dir(&self.root, added_at, &id);
        let item = ItemJson {
            schema_version: crate::model::ITEM_SCHEMA_VERSION,
            id: id.clone(),
            title,
            note: String::new(),
            tags: Vec::new(),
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
            source_path,
            source_url: None,
            author: None,
            published_at: None,
            excerpt: None,
            reading_min: 0,
            duration_ms: 0,
            cover: None,
            read: true,
            read_progress: 0.0,
            highlights: Vec::new(),
            failed_images: Vec::new(),
            deleted_at: None,
        };

        let mut moved = false;
        let result = (|| -> Result<()> {
            fs::create_dir_all(staging.join("files"))?;
            let original = staging.join("files").join(format!("original.{ext}"));
            atomic_write(&original, &bytes)?;
            set_mtime(&original, source_mtime);
            write_item_json(&staging, &item)?;
            if let Some(parent) = final_dir.parent() {
                fs::create_dir_all(parent)?;
            }
            if final_dir.exists() {
                return Err(CoreError::Locked(format!(
                    "条目目录已存在：{}",
                    final_dir.display()
                )));
            }
            move_dir(&staging, &final_dir)?;
            moved = true;
            self.db()?.upsert(&item, false, None)?;
            Ok(())
        })();

        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
            if moved {
                let _ = fs::remove_dir_all(&final_dir);
            }
        }
        result?;
        Ok(ImportOutcome::Imported(id))
    }

    fn capture_images(
        &self,
        payload: &CapturePayload,
        resolved: &HashMap<String, DownloadResult>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport> {
        let total = payload.images.len();
        let mut report = CaptureReport::default();
        let tags = normalize_tags(&payload.tags);
        let folders = self.valid_capture_folders(&payload.folders)?;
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
                    if self.db()?.find_by_sha(&downloaded.sha256)?.is_some() {
                        report.duplicates += 1;
                    } else {
                        match self.store_captured_image(
                            image,
                            &payload.source,
                            &downloaded,
                            &tags,
                            &folders,
                            &note,
                        ) {
                            Ok(id) => {
                                report.accepted += 1;
                                report.items.push(id);
                            }
                            Err(error) => report.failed.push((image.url.clone(), reason(&error))),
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

    fn store_captured_image(
        &self,
        image: &CaptureImage,
        source: &crate::api::CaptureSource,
        downloaded: &capture::DownloadedImage,
        tags: &[String],
        folders: &[FolderId],
        note: &str,
    ) -> Result<ItemId> {
        let title = [image.alt.trim(), image.caption.trim(), source.title.trim()]
            .into_iter()
            .find(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                url_filename(&image.url).map(|name| {
                    Path::new(&name)
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or("未命名")
                        .to_string()
                })
            })
            .unwrap_or_else(|| "未命名".to_string());
        let filename =
            url_filename(&image.url).unwrap_or_else(|| format!("image.{}", downloaded.ext));
        let added_at = now_ms();
        let id = new_id("cap");
        let staging = self.meta_dir.join(STAGING_DIR).join(&id);
        let final_dir = item_dir(&self.root, added_at, &id);
        let item = ItemJson {
            schema_version: crate::model::ITEM_SCHEMA_VERSION,
            id: id.clone(),
            title,
            note: note.to_string(),
            tags: tags.to_vec(),
            folders: folders.to_vec(),
            favorite: false,
            kind: ItemKind::Image,
            status: ItemStatus::Inbox,
            added_at: ms_to_rfc3339(added_at),
            original_filename: filename,
            ext: downloaded.ext.to_string(),
            bytes: downloaded.bytes.len() as u64,
            width: downloaded.width,
            height: downloaded.height,
            sha256: downloaded.sha256.clone(),
            palette: downloaded.palette.clone(),
            source_path: None,
            source_url: effective_image_source_url(image, source),
            author: effective_image_author(image, source),
            published_at: clean_option(source.published_at.as_deref()),
            excerpt: clean_option(source.excerpt.as_deref()),
            reading_min: 0,
            duration_ms: 0,
            cover: None,
            read: false,
            read_progress: 0.0,
            highlights: Vec::new(),
            failed_images: Vec::new(),
            deleted_at: None,
        };

        let mut moved = false;
        let result = (|| -> Result<()> {
            fs::create_dir_all(staging.join("files"))?;
            let original = staging
                .join("files")
                .join(format!("original.{}", downloaded.ext));
            atomic_write(&original, &downloaded.bytes)?;
            write_item_json(&staging, &item)?;
            if let Some(parent) = final_dir.parent() {
                fs::create_dir_all(parent)?;
            }
            if final_dir.exists() {
                return Err(CoreError::Locked(format!(
                    "条目目录已存在：{}",
                    final_dir.display()
                )));
            }
            move_dir(&staging, &final_dir)?;
            moved = true;
            self.db()?.upsert(&item, false, None)?;
            Ok(())
        })();

        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
            if moved {
                let _ = fs::remove_dir_all(&final_dir);
            }
        }
        result?;
        Ok(id)
    }

    fn capture_article(
        &self,
        payload: &CapturePayload,
        resolved: &HashMap<String, DownloadResult>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport> {
        let article = payload
            .article
            .as_ref()
            .ok_or_else(|| CoreError::Unsupported("文章捕获缺少 article".to_string()))?;

        let source_url = payload.source.url.trim();
        let markdown_sha = hex_lower(&Sha256::digest(article.markdown.as_bytes()));
        let source_url_norm = article::normalize_url(Some(source_url));
        let title = {
            let from_source = payload.source.title.trim();
            if from_source.is_empty() {
                article::first_heading(&article.markdown)
                    .unwrap_or_else(|| "未命名文章".to_string())
            } else {
                from_source.to_string()
            }
        };

        if self
            .db()?
            .find_article_duplicate(&source_url_norm, &markdown_sha)?
            .is_some()
        {
            progress(ImportProgress {
                done: 1,
                total: 1,
                current: title,
                duplicates: 1,
                failed: 0,
            });
            return Ok(CaptureReport {
                duplicates: 1,
                ..Default::default()
            });
        }

        let tags = normalize_tags(&payload.tags);
        let folders = self.valid_capture_folders(&payload.folders)?;
        let note = payload.note.trim().to_string();

        let id = new_id("cap");
        let added_at = now_ms();
        let staging = self.meta_dir.join(STAGING_DIR).join(&id);
        let final_dir = item_dir(&self.root, added_at, &id);
        let mut report = CaptureReport::default();
        let mut mapping: HashMap<String, String> = HashMap::new();
        let mut cover: Option<(String, capture::DownloadedImage)> = None;
        let mut moved = false;
        let article_for_closure = article.clone();

        let result = (|| -> Result<()> {
            fs::create_dir_all(staging.join("files"))?;
            for (idx, image) in payload.images.iter().enumerate() {
                let key = capture_image_key(idx, image);
                let outcome = resolved
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| Err("missing_image".to_string()));
                match outcome {
                    Ok(downloaded) => {
                        let relative =
                            if image.role.eq_ignore_ascii_case("cover") && cover.is_none() {
                                format!("files/cover.{}", downloaded.ext)
                            } else {
                                format!(
                                    "files/inline/{}.{}",
                                    &downloaded.sha256[..8],
                                    downloaded.ext
                                )
                            };
                        let path = staging.join(&relative);
                        if !path.is_file() {
                            atomic_write(&path, &downloaded.bytes)?;
                        }
                        add_capture_mapping(&mut mapping, source_url, &image.url, &relative);
                        if relative.starts_with("files/cover.") && cover.is_none() {
                            cover = Some((relative, downloaded));
                        }
                    }
                    Err(reason) => report.failed.push((image.url.clone(), reason)),
                }
            }

            let rewritten = article::rewrite_markdown_urls(&article_for_closure.markdown, &mapping);
            // 来源没有正文 HTML（如 X 页面刻意不抓残缺的整页虚拟滚动快照）时，
            // 不再把 Markdown 临时转成的替身页冒充网页快照，直接不落盘 snapshot.html，
            // 桌面端会自动只呈现「纯净阅读」。非 X 网页照常带完整 HTML，行为不变。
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
            let text = if article_for_closure.text.trim().is_empty() {
                article::plain_text(&rewritten)
            } else {
                article_for_closure.text.clone()
            };
            let reading_min = if article_for_closure.reading_min > 0 {
                article_for_closure.reading_min
            } else {
                estimate_reading_min(&text)
            };
            let excerpt = clean_option(payload.source.excerpt.as_deref()).or_else(|| {
                let excerpt = article::truncate_utf8(&text, 200).replace('\n', " ");
                clean_option(Some(&excerpt))
            });
            let (width, height, palette, cover_rel) = match &cover {
                Some((relative, downloaded)) => (
                    downloaded.width,
                    downloaded.height,
                    downloaded.palette.clone(),
                    Some(relative.clone()),
                ),
                None => (0, 0, Vec::new(), None),
            };
            let failed_images: Vec<String> = report
                .failed
                .iter()
                .map(|(url, _)| url.clone())
                .collect();

            let item = ItemJson {
                schema_version: crate::model::ITEM_SCHEMA_VERSION,
                id: id.clone(),
                title: title.clone(),
                note: note.clone(),
                tags: tags.clone(),
                folders: folders.clone(),
                favorite: false,
                kind: ItemKind::Article,
                status: ItemStatus::Inbox,
                added_at: ms_to_rfc3339(added_at),
                original_filename: "content.md".to_string(),
                ext: "md".to_string(),
                bytes: rewritten.len() as u64,
                width,
                height,
                sha256: markdown_sha.clone(),
                palette,
                source_path: None,
                source_url: clean_option(Some(source_url)),
                author: clean_option(payload.source.author.as_deref()),
                published_at: clean_option(payload.source.published_at.as_deref()),
                excerpt,
                reading_min,
                duration_ms: 0,
                cover: cover_rel,
                read: false,
                read_progress: 0.0,
                highlights: Vec::new(),
                failed_images,
                deleted_at: None,
            };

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
            write_item_json(&staging, &item)?;
            if let Some(parent) = final_dir.parent() {
                fs::create_dir_all(parent)?;
            }
            if final_dir.exists() {
                return Err(CoreError::Locked(format!(
                    "条目目录已存在：{}",
                    final_dir.display()
                )));
            }
            move_dir(&staging, &final_dir)?;
            moved = true;
            let index_text = article::index_text(&rewritten);
            self.db()?.upsert(&item, false, Some(&index_text))?;
            report.accepted = 1;
            report.items.push(id.clone());
            Ok(())
        })();

        if result.is_err() {
            let _ = fs::remove_dir_all(&staging);
            if moved {
                let _ = fs::remove_dir_all(&final_dir);
            }
        }
        result?;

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
    if let Some(favorite) = patch.favorite {
        item.favorite = favorite;
    }
    if let Some(status) = patch.status {
        item.status = status;
    }
    if let Some(url) = &patch.source_url {
        let trimmed = url.trim();
        item.source_url = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    if let Some(read) = patch.read {
        item.read = read;
    }
    if let Some(progress) = patch.read_progress {
        item.read_progress = progress.clamp(0.0, 1.0);
    }
    if let Some(highlights) = &patch.highlights {
        item.highlights = highlights.clone();
    }
    Ok(())
}

fn format_ext(format: ImageFormat) -> Option<&'static str> {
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

fn is_supported_ext(ext: &str) -> bool {
    let is_image = matches!(
        ext.to_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico"
    );
    is_image || video::is_video_ext(ext)
}

fn is_known_unsupported(ext: &str) -> bool {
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
    ) || video::is_unsupported_video_ext(ext)
}

fn collect_dir(dir: &Path, work: &mut Vec<Work>) {
    for entry in walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_map(|entry| entry.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default()
            .to_lowercase();
        if is_supported_ext(&ext) || is_known_unsupported(&ext) {
            work.push(Work::File(path.to_path_buf()));
        }
    }
}

fn title_from(filename: &str, fallback: &str) -> String {
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .unwrap_or(fallback);
    stem.to_string()
}

fn set_mtime(path: &Path, mtime_ms: i64) {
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

/// 条目原件：优先 `files/original.*`，找不到再回退为 `files/` 下第一个文件。
///
/// 视频条目的 `files/` 里还有 `poster.jpg`，不能随便取第一个。
/// 小写、不带点的扩展名；没有扩展名时为空串。
fn file_ext(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_lowercase()
}

fn original_file(item_dir: &Path) -> Option<PathBuf> {
    let mut first_file = None;
    let mut first_video = None;
    for entry in fs::read_dir(item_dir.join("files")).ok()?.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let stem = path.file_stem().and_then(|stem| stem.to_str());
        if stem.is_some_and(|stem| stem == "original") {
            return Some(path);
        }
        // 视频条目里 `poster.jpg` 只是封面：原件优先视频扩展名，绝不把封面当原片。
        if matches!(file_ext(&path).as_str(), "mp4" | "mov" | "m4v") {
            first_video.get_or_insert(path);
        } else if !stem.is_some_and(|stem| stem == "poster") {
            first_file.get_or_insert(path);
        }
    }
    first_video.or(first_file)
}

/// 视频封面帧在条目目录 `files/` 下的文件名。
const VIDEO_POSTER: &str = "poster.jpg";
/// 视频封面帧的 JPEG 质量。
const POSTER_JPEG_QUALITY: u8 = 85;

/// 把封面帧编码成 JPEG 字节。
fn encode_poster(poster: &image::DynamicImage) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut bytes);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cursor, POSTER_JPEG_QUALITY)
        .encode_image(poster)
        .map_err(|error| CoreError::Io(std::io::Error::other(error)))?;
    Ok(bytes)
}

/// 流式计算文件的 SHA-256，返回 `(小写十六进制, 字节数)`。
fn sha256_file(path: &Path) -> Result<(String, u64)> {
    let mut file = io::BufReader::new(fs::File::open(path)?);
    let mut hasher = Sha256::new();
    let mut bytes = 0u64;
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let read = io::Read::read(&mut file, &mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        bytes += read as u64;
    }
    Ok((hex_lower(&hasher.finalize()), bytes))
}

fn empty_exif() -> Exif {
    Exif {
        camera: None,
        lens: None,
        taken_at: None,
        iso: None,
        aperture: None,
        shutter: None,
        focal: None,
    }
}

/// 单图级原页优先；为空时回退整个来源页（保持旧行为）。
fn effective_image_source_url(
    image: &CaptureImage,
    source: &crate::api::CaptureSource,
) -> Option<String> {
    clean_option(image.source_url.as_deref()).or_else(|| clean_option(Some(source.url.as_str())))
}

/// 单图级作者优先；为空时回退来源作者。
fn effective_image_author(
    image: &CaptureImage,
    source: &crate::api::CaptureSource,
) -> Option<String> {
    clean_option(image.author.as_deref()).or_else(|| clean_option(source.author.as_deref()))
}

fn clean_option(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

/// 网页视频原件扩展名：优先按 `Content-Type`，其次按视频 URL 的后缀，都不认识时用 `mp4`。
fn captured_video_ext(content_type: &str, video_url: &str) -> String {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let from_mime = match mime.as_str() {
        "video/mp4" => Some("mp4"),
        "video/quicktime" => Some("mov"),
        "video/x-m4v" => Some("m4v"),
        _ => None,
    };
    if let Some(ext) = from_mime {
        return ext.to_string();
    }
    url_filename(video_url)
        .map(|name| file_ext(Path::new(&name)))
        .filter(|ext| video::is_video_ext(ext))
        .unwrap_or_else(|| "mp4".to_string())
}

fn url_filename(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    parsed
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .last()
        .map(ToOwned::to_owned)
}

fn estimate_reading_min(text: &str) -> u32 {
    ((text.chars().count() as f64 / 500.0).ceil() as u32).max(1)
}

type DownloadResult = std::result::Result<capture::DownloadedImage, String>;

fn capture_image_key(index: usize, image: &CaptureImage) -> String {
    if image.data_base64.is_some() {
        format!("inline:{index}:{}", image.url)
    } else {
        format!("url:{}", image.url)
    }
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

fn source_image(item_dir: &Path) -> Option<PathBuf> {
    let item = read_item_json(item_dir).ok()?;
    if item.kind == ItemKind::Video {
        // 缩略图、导出与调色板都看封面帧，不读整段视频。
        let poster = item_dir.join("files").join(VIDEO_POSTER);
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

fn reason(error: &CoreError) -> String {
    match error {
        CoreError::NotFound(message) => format!("找不到：{message}"),
        CoreError::Io(error) => format!("读写失败：{error}"),
        CoreError::Unsupported(message) => message.clone(),
        CoreError::Corrupt(message) => format!("数据损坏：{message}"),
        CoreError::Locked(message) => format!("被占用：{message}"),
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
