//! 剪藏正文配图目录与图库出处解析（只读派生，不修改任何文件）。

use std::path::Path;

#[cfg(test)]
use std::cell::Cell;

use crate::api::{
    ClipImageBackfill, ClipImageCatalog, ClipImageEntry, ClipImagePage, ItemId, ItemKind,
    ResolvedItemSource, Result,
};
use crate::clip_images::{
    article_image_slots, normalize_article_dest, resolve_article_image_path, slot_position,
};
use crate::index::ClipImageRow;
use crate::model::read_item_json;
use crate::util::item_dir;

// 读取计数器按线程隔离：并行单测互不干扰，也避免其它模块的只读解析误计入。
#[cfg(test)]
thread_local! {
    static CLIP_BACKFILL_ITEM_READS: Cell<usize> = const { Cell::new(0) };
    static CLIP_BACKFILL_MARKDOWN_READS: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_clip_backfill_read_counters() {
    CLIP_BACKFILL_ITEM_READS.with(|count| count.set(0));
    CLIP_BACKFILL_MARKDOWN_READS.with(|count| count.set(0));
}

#[cfg(test)]
fn clip_backfill_item_reads() -> usize {
    CLIP_BACKFILL_ITEM_READS.with(Cell::get)
}

#[cfg(test)]
fn clip_backfill_markdown_reads() -> usize {
    CLIP_BACKFILL_MARKDOWN_READS.with(Cell::get)
}

impl super::Fullfold {
    fn read_article_markdown(article_dir: &Path) -> Option<String> {
        #[cfg(test)]
        CLIP_BACKFILL_MARKDOWN_READS.with(|count| count.set(count.get() + 1));
        std::fs::read_to_string(article_dir.join("files").join("content.md")).ok()
    }

    fn read_clip_article_json(article_dir: &Path) -> Result<crate::model::ItemJson> {
        #[cfg(test)]
        CLIP_BACKFILL_ITEM_READS.with(|count| count.set(count.get() + 1));
        read_item_json(article_dir)
    }

    /// 把派生索引的一行组装成目录条目（只在有界的一页内校验本地文件路径）。
    fn clip_entry_from_row(
        &self,
        row: ClipImageRow,
        source_map: &std::collections::HashMap<(String, String), (ItemId, bool)>,
        legacy_keys: &std::collections::HashSet<(String, String)>,
    ) -> ClipImageEntry {
        let dir = item_dir(&self.root, row.added_at, &row.article_id);
        let (file_path, unavailable) = match resolve_article_image_path(&dir, &row.dest) {
            Ok(path) => (Some(path), None),
            Err(reason) => (None, Some(reason)),
        };
        let direct = source_map.get(&(row.article_id.clone(), row.dest.clone()));
        let mut gallery_unconfirmed = false;
        let (gallery_id, gallery_trashed) = match direct {
            Some((id, trashed)) => (Some(id.clone()), *trashed),
            None => {
                // 旧条目只有来源网址 + 原始文件名吻合：内容可能已变，不能认定已入库，
                // 仅提示「未确认」，不跳转、不计入已入库数量。
                let url_norm = crate::article::normalize_url(row.source_url.as_deref());
                if !url_norm.is_empty() {
                    let filename = Path::new(&row.dest)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .map(str::to_lowercase)
                        .unwrap_or_default();
                    if !filename.is_empty() && legacy_keys.contains(&(url_norm, filename)) {
                        gallery_unconfirmed = true;
                    }
                }
                (None, false)
            }
        };
        let (width, height) = if row.width > 0 && row.height > 0 {
            (row.width, row.height)
        } else {
            file_path
                .as_deref()
                .and_then(|path| image::image_dimensions(path).ok())
                .unwrap_or((0, 0))
        };
        ClipImageEntry {
            article_id: row.article_id,
            article_title: row.article_title,
            author: row.author,
            source_url: row.source_url,
            added_at: row.added_at,
            published_at: row.published_at,
            dest: row.dest,
            index: row.slot_index,
            total: row.slot_total,
            width,
            height,
            file_path,
            unavailable,
            gallery_id,
            gallery_trashed,
            gallery_unconfirmed,
        }
    }

    /// 按偏移分页读取派生剪藏配图目录：只查索引里的派生槽位与图库出处，不读文章 JSON/Markdown。
    pub(crate) fn clip_images_page_impl(
        &self,
        offset: usize,
        limit: usize,
        reset_unreadable_retry_cursor: bool,
    ) -> Result<ClipImagePage> {
        // 仅显式刷新/打开第一页时重置 unreadable 轮转游标；自动增量刷新保留轮转进度。
        if offset == 0 && reset_unreadable_retry_cursor {
            *self.unreadable_retry_cursor.lock().unwrap() = None;
        }
        let (rows, total, pending_articles, unreadable_articles, source_map, legacy_keys) = {
            let db = self.db()?;
            let total = db.clip_image_row_count()?;
            let rows = if offset >= total {
                Vec::new()
            } else {
                db.clip_image_rows_page(offset, limit.max(1))?
            };
            (
                rows,
                total,
                db.clip_pending_article_count()?,
                db.clip_unreadable_article_count()?,
                db.gallery_source_map(&self.library_id())?,
                db.legacy_gallery_candidate_keys()?,
            )
        };
        let entries: Vec<ClipImageEntry> = rows
            .into_iter()
            .map(|row| self.clip_entry_from_row(row, &source_map, &legacy_keys))
            .collect();
        let served = entries.len();
        let next_offset = (offset.saturating_add(served) < total).then_some(offset + served);
        Ok(ClipImagePage {
            entries,
            total,
            next_offset,
            pending_articles,
            unreadable_articles,
        })
    }

    /// 派生读取全部剪藏正文配图：只读派生索引，不读文章 JSON/Markdown、不写库。
    pub(crate) fn clip_images_impl(&self) -> Result<ClipImageCatalog> {
        let total = self.db()?.clip_image_row_count()?;
        let page = if total == 0 {
            self.clip_images_page_impl(0, 1, false)?
        } else {
            self.clip_images_page_impl(0, total, false)?
        };
        Ok(ClipImageCatalog {
            entries: page.entries,
            unreadable_articles: page.unreadable_articles,
        })
    }

    /// 有界后台增量加载一步：只读取最多 `limit` 篇尚未进入派生缓存的文章并写入槽位。
    pub(crate) fn clip_images_backfill_step_impl(
        &self,
        limit: usize,
    ) -> Result<ClipImageBackfill> {
        let limit = limit.clamp(1, 128);
        let batch = self.db()?.active_articles_missing_clip_cache(limit)?;
        let mut processed_articles = 0usize;
        let mut added_entries = 0usize;
        for (article_id, added_at) in batch {
            processed_articles += 1;
            let dir = item_dir(&self.root, added_at, &article_id);
            match Self::read_clip_article_json(&dir) {
                Ok(article) if article.kind == ItemKind::Article && article.deleted_at.is_none() => {
                    let markdown = Self::read_article_markdown(&dir);
                    let slots = article_image_slots(&article, markdown.as_deref());
                    let db = self.db()?;
                    if db.article_still_active(&article_id)? {
                        db.replace_clip_article_rows(&article_id, &slots)?;
                        added_entries += slots.len();
                    }
                }
                Ok(_) | Err(_) => {
                    let db = self.db()?;
                    if db.article_still_active(&article_id)? {
                        db.mark_clip_article_unreadable(&article_id)?;
                    }
                }
            }
        }
        let db = self.db()?;
        Ok(ClipImageBackfill {
            processed_articles,
            added_entries,
            pending_articles: db.clip_pending_article_count()?,
            unreadable_articles: db.clip_unreadable_article_count()?,
        })
    }

    /// 主动重试读取失败的活跃文章：有界、只碰 unreadable 缓存，不重读正常文章。
    ///
    /// 每次从上次游标之后取下一批，到尾部自动回绕，确保队首永久失败不会饿死后续旧条目。
    pub(crate) fn clip_images_retry_unreadable_step_impl(
        &self,
        limit: usize,
    ) -> Result<ClipImageBackfill> {
        let limit = limit.clamp(1, 32);
        let cursor = self.unreadable_retry_cursor.lock().unwrap().clone();
        let mut batch = self
            .db()?
            .clip_unreadable_articles_after(limit, cursor.as_ref())?;
        if batch.is_empty() && cursor.is_some() {
            batch = self.db()?.clip_unreadable_articles_after(limit, None)?;
        }
        let next_cursor = if batch.len() < limit {
            None
        } else {
            batch
                .last()
                .map(|(id, added_at)| (*added_at, id.clone()))
        };
        let mut processed_articles = 0usize;
        let mut added_entries = 0usize;
        for (article_id, added_at) in batch {
            processed_articles += 1;
            let dir = item_dir(&self.root, added_at, &article_id);
            match Self::read_clip_article_json(&dir) {
                Ok(article) if article.kind == ItemKind::Article && article.deleted_at.is_none() => {
                    let markdown = Self::read_article_markdown(&dir);
                    let slots = article_image_slots(&article, markdown.as_deref());
                    let db = self.db()?;
                    if db.article_still_active(&article_id)? {
                        db.replace_clip_article_rows(&article_id, &slots)?;
                        added_entries += slots.len();
                    }
                }
                Ok(_) | Err(_) => {
                    let db = self.db()?;
                    if db.article_still_active(&article_id)? {
                        db.mark_clip_article_unreadable(&article_id)?;
                    }
                }
            }
        }
        *self.unreadable_retry_cursor.lock().unwrap() = next_cursor;
        let db = self.db()?;
        Ok(ClipImageBackfill {
            processed_articles,
            added_entries,
            pending_articles: db.clip_pending_article_count()?,
            unreadable_articles: db.clip_unreadable_article_count()?,
        })
    }

    /// 解析图库图片出处：只保留当前库、未删除且正文仍引用该配图的文章。
    pub(crate) fn item_sources_impl(&self, gallery_item_id: &ItemId) -> Result<Vec<ResolvedItemSource>> {
        let located = self.locate(gallery_item_id)?;
        let item = read_item_json(&located.dir)?;
        if item.sources.is_empty() {
            return Ok(Vec::new());
        }
        let mut out: Vec<ResolvedItemSource> = Vec::new();
        for source in &item.sources {
            // 跨库保护：出处只在创建关联的那个资料库里生效。
            if source.library_id != self.library_id() {
                continue;
            }
            let Ok(dest) = normalize_article_dest(&source.dest) else {
                continue;
            };
            let Ok(article_loc) = self.locate(&source.article_id) else {
                continue;
            };
            if article_loc.trashed {
                continue;
            }
            let Ok(article) = read_item_json(&article_loc.dir) else {
                continue;
            };
            if article.kind != ItemKind::Article || article.deleted_at.is_some() {
                continue;
            }
            let markdown = Self::read_article_markdown(&article_loc.dir);
            let slots = article_image_slots(&article, markdown.as_deref());
            let Some((index, total)) = slot_position(&slots, &dest) else {
                continue;
            };
            if out
                .iter()
                .any(|existing| existing.article_id == source.article_id && existing.dest == dest)
            {
                continue;
            }
            let file_path = resolve_article_image_path(&article_loc.dir, &dest).ok();
            out.push(ResolvedItemSource {
                article_id: article.id.clone(),
                dest,
                article_title: article.title.clone(),
                author: article.author.clone(),
                source_url: article.source_url.clone(),
                added_at: crate::util::rfc3339_to_ms(&article.added_at).unwrap_or(0),
                published_at: article.published_at.clone(),
                index,
                total,
                file_path,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Backend;
    use std::fs;
    use std::path::PathBuf;

    fn png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(width, height, image::Rgba(color));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn write_article(root: &Path, id: &str, day: &str) -> PathBuf {
        let dir = root.join("2026").join("2026-12").join(id);
        let dest = "files/inline/same.jpg";
        fs::create_dir_all(dir.join("files").join("inline")).unwrap();
        fs::write(dir.join(dest), png(4, 3, [10, 20, 30, 255])).unwrap();
        let markdown = format!("# {id}\n\n![图]({dest})\n");
        fs::write(dir.join("files").join("content.md"), markdown.as_bytes()).unwrap();
        let item = serde_json::json!({
            "schema_version": 1,
            "id": id,
            "title": id,
            "kind": "article",
            "added_at": format!("2026-12-{day}T00:00:00.000Z"),
            "original_filename": "content.md",
            "ext": "md",
            "bytes": markdown.len(),
            "width": 4,
            "height": 3,
            "sha256": "articlehash",
            "source_url": "https://example.com/same",
            "author": "作者",
            "published_at": "2026-12-17",
            "inline_images": [{"path": dest, "width": 4, "height": 3}],
        });
        fs::write(dir.join("item.json"), serde_json::to_vec_pretty(&item).unwrap()).unwrap();
        dir
    }

    // 读取计数器是进程级原子量：同模块两个回归串行执行，避免互相清零/累加。
    static COUNTER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn repeated_catalog_entry_never_rereads_articles_and_backfill_is_bounded() {
        let _guard = COUNTER_LOCK.lock().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        for (id, day) in [("cap_a", "17"), ("cap_b", "18"), ("cap_c", "19")] {
            write_article(&root, id, day);
        }
        let backend = super::super::Fullfold::open(&root).unwrap();
        reset_clip_backfill_read_counters();

        // 首次与重复进入目录：都直接读派生索引，不重读任何文章 JSON/Markdown。
        let first = backend.clip_images_page(0, 2).unwrap();
        assert_eq!(first.total, 3);
        assert_eq!(first.pending_articles, 0);
        let second = backend.clip_images_page(0, 2).unwrap();
        assert_eq!(second.entries, first.entries);
        assert_eq!(backend.clip_images().unwrap().entries.len(), 3);
        assert_eq!(clip_backfill_item_reads(), 0);
        assert_eq!(clip_backfill_markdown_reads(), 0);

        // 模拟旧库/缓存缺失：目录先返回已索引部分与待处理数量，不阻塞全量读取。
        backend.db().unwrap().clear_clip_cache_for_tests().unwrap();
        reset_clip_backfill_read_counters();
        let empty = backend.clip_images_page(0, 10).unwrap();
        assert_eq!(empty.total, 0);
        assert_eq!(empty.pending_articles, 3);
        assert_eq!(clip_backfill_item_reads(), 0);

        // 有界后台增量：每步最多读 limit 篇，只读缺失缓存的文章。
        let step1 = backend.clip_images_backfill_step(2).unwrap();
        assert_eq!(step1.processed_articles, 2);
        assert_eq!(step1.added_entries, 2);
        assert_eq!(step1.pending_articles, 1);
        assert_eq!(clip_backfill_item_reads(), 2);
        assert_eq!(clip_backfill_markdown_reads(), 2);
        // 重复读当前页不额外读文章。
        let partial = backend.clip_images_page(0, 10).unwrap();
        assert_eq!(partial.total, 2);
        assert_eq!(partial.pending_articles, 1);
        assert_eq!(clip_backfill_item_reads(), 2);

        let step2 = backend.clip_images_backfill_step(2).unwrap();
        assert_eq!(step2.processed_articles, 1);
        assert_eq!(step2.pending_articles, 0);
        assert_eq!(clip_backfill_item_reads(), 3);
        let full = backend.clip_images_page(0, 10).unwrap();
        assert_eq!(full.total, 3);
        assert_eq!(full.pending_articles, 0);
        // 再次进入/刷新目录仍为零文章读取，不因重复打开放大读取量。
        let again = backend.clip_images_page(0, 10).unwrap();
        assert_eq!(again.entries, full.entries);
        assert_eq!(clip_backfill_item_reads(), 3);
        assert_eq!(clip_backfill_markdown_reads(), 3);
    }

    #[test]
    fn unreadable_retry_is_bounded_and_only_rereads_failed_articles() {
        let _guard = COUNTER_LOCK.lock().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let dir_a = write_article(&root, "cap_retry_a", "17");
        let _dir_b = write_article(&root, "cap_retry_b", "18");
        let dir_c = write_article(&root, "cap_retry_c", "19");
        let backend = super::super::Fullfold::open(&root).unwrap();
        // 让 a、c 暂时读不到 item.json，模拟瞬时不可读；b 保持正常。
        let a_json = dir_a.join("item.json");
        let a_bak = dir_a.join("item.json.bak");
        let c_json = dir_c.join("item.json");
        let c_bak = dir_c.join("item.json.bak");
        fs::rename(&a_json, &a_bak).unwrap();
        fs::rename(&c_json, &c_bak).unwrap();
        backend.db().unwrap().clear_clip_cache_for_tests().unwrap();
        reset_clip_backfill_read_counters();
        let first = backend.clip_images_backfill_step(10).unwrap();
        assert_eq!(first.processed_articles, 3);
        assert_eq!(first.added_entries, 1, "只有正常的 b 写入槽位");
        assert_eq!(first.unreadable_articles, 2);
        assert_eq!(first.pending_articles, 0);

        // 主动重试每步只读 limit 篇 unreadable 文章，绝不重读正常文章。
        reset_clip_backfill_read_counters();
        let retry_fail = backend.clip_images_retry_unreadable_step(1).unwrap();
        assert_eq!(retry_fail.processed_articles, 1);
        assert_eq!(retry_fail.added_entries, 0);
        assert_eq!(retry_fail.unreadable_articles, 2);
        assert_eq!(clip_backfill_item_reads(), 1);
        assert_eq!(clip_backfill_markdown_reads(), 0);

        // 游标已越过刚失败的 c：下一次先轮转到后面的 a（仍失败），不重读正常 b。
        fs::rename(&c_bak, &c_json).unwrap();
        reset_clip_backfill_read_counters();
        let retry_a_first = backend.clip_images_retry_unreadable_step(1).unwrap();
        assert_eq!(retry_a_first.processed_articles, 1);
        assert_eq!(retry_a_first.added_entries, 0);
        assert_eq!(retry_a_first.unreadable_articles, 2);
        assert_eq!(clip_backfill_item_reads(), 1);
        assert_eq!(clip_backfill_markdown_reads(), 0);

        // 修复 a 后再重试：回绕到已修复的 c 并恢复它，a 仍标记未读直到下一轮。
        fs::rename(&a_bak, &a_json).unwrap();
        reset_clip_backfill_read_counters();
        let retry_c = backend.clip_images_retry_unreadable_step(1).unwrap();
        assert_eq!(retry_c.processed_articles, 1);
        assert_eq!(retry_c.added_entries, 1);
        assert_eq!(retry_c.unreadable_articles, 1);
        assert_eq!(clip_backfill_item_reads(), 1);
        assert_eq!(clip_backfill_markdown_reads(), 1);

        // 下一轮恢复 a：全部恢复，unreadable 清零。
        reset_clip_backfill_read_counters();
        let retry_a = backend.clip_images_retry_unreadable_step(1).unwrap();
        assert_eq!(retry_a.processed_articles, 1);
        assert_eq!(retry_a.added_entries, 1);
        assert_eq!(retry_a.unreadable_articles, 0);
        assert_eq!(clip_backfill_item_reads(), 1);

        // 再重试无待处理文章：零读取；目录分页也不重读文章。
        reset_clip_backfill_read_counters();
        let idle = backend.clip_images_retry_unreadable_step(8).unwrap();
        assert_eq!(idle.processed_articles, 0);
        assert_eq!(idle.added_entries, 0);
        assert_eq!(idle.unreadable_articles, 0);
        let page = backend.clip_images_page(0, 10).unwrap();
        assert_eq!(page.total, 3);
        assert_eq!(page.unreadable_articles, 0);
        assert_eq!(clip_backfill_item_reads(), 0);
        assert_eq!(clip_backfill_markdown_reads(), 0);
    }

    #[test]
    fn unreadable_retry_rotates_past_permanently_failed_head_and_resets_on_refresh() {
        let _guard = COUNTER_LOCK.lock().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let perm_1 = write_article(&root, "cap_perm_1", "19");
        let perm_2 = write_article(&root, "cap_perm_2", "18");
        let ok_1 = write_article(&root, "cap_ok_1", "17");
        let ok_2 = write_article(&root, "cap_ok_2", "16");
        let backend = super::super::Fullfold::open(&root).unwrap();
        let mut backups = Vec::new();
        for dir in [&perm_1, &perm_2, &ok_1, &ok_2] {
            let json = dir.join("item.json");
            let bak = dir.join("item.json.bak");
            fs::rename(&json, &bak).unwrap();
            backups.push((json, bak));
        }
        backend.db().unwrap().clear_clip_cache_for_tests().unwrap();
        let seeded = backend.clip_images_backfill_step(10).unwrap();
        assert_eq!(seeded.unreadable_articles, 4);

        // 修复后面两篇旧条目，队首两篇保持永久失败。
        fs::rename(&ok_1.join("item.json.bak"), &ok_1.join("item.json")).unwrap();
        fs::rename(&ok_2.join("item.json.bak"), &ok_2.join("item.json")).unwrap();

        // 第一批仍只取队首两篇失败项（有界），游标推进到它们之后。
        let first = backend.clip_images_retry_unreadable_step(2).unwrap();
        assert_eq!((first.processed_articles, first.added_entries), (2, 0));
        assert_eq!(first.unreadable_articles, 4);

        // 下一次重试轮转到后面的旧条目并成功恢复，不再被队首永久失败饿死。
        let second = backend.clip_images_retry_unreadable_step(2).unwrap();
        assert_eq!((second.processed_articles, second.added_entries), (2, 2));
        assert_eq!(second.unreadable_articles, 2);

        let wrapped = backend.clip_images_retry_unreadable_step(1).unwrap();
        assert_eq!((wrapped.processed_articles, wrapped.added_entries), (1, 0));
        assert_eq!(wrapped.unreadable_articles, 2, "回绕后重试队首永久失败项");
        // 此时游标在 perm_1 之后；若不复位，下一次会直接命中已修复的 perm_2。
        fs::rename(&perm_2.join("item.json.bak"), &perm_2.join("item.json")).unwrap();
        let page = backend.clip_images_page_with_reset(0, 10, true).unwrap();
        assert!(page.total >= 2);
        let after_refresh = backend.clip_images_retry_unreadable_step(1).unwrap();
        assert_eq!(
            (after_refresh.processed_articles, after_refresh.added_entries),
            (1, 0),
            "显式刷新第一页必须把轮转游标重置回队首"
        );
        let next = backend.clip_images_retry_unreadable_step(1).unwrap();
        assert_eq!((next.processed_articles, next.added_entries), (1, 1));
        assert_eq!(next.unreadable_articles, 1);

        // 再修复 perm_1 后，轮转到尾部会回绕并恢复最后一项。
        fs::rename(&perm_1.join("item.json.bak"), &perm_1.join("item.json")).unwrap();
        let final_step = backend.clip_images_retry_unreadable_step(1).unwrap();
        assert_eq!((final_step.processed_articles, final_step.added_entries), (1, 1));
        assert_eq!(final_step.unreadable_articles, 0);

        // 切库/重开新实例不继承旧游标（独立库游标从队首开始）。
        let tmp2 = tempfile::tempdir().unwrap();
        let root2 = tmp2.path().join("library2");
        write_article(&root2, "cap_new_head", "18");
        let other = super::super::Fullfold::open(&root2).unwrap();
        assert_eq!(other.clip_images_retry_unreadable_step(1).unwrap().processed_articles, 0);
        let _ = backups;
    }

    #[test]
    fn automatic_incremental_first_page_refresh_preserves_unreadable_rotation_cursor() {
        let _guard = COUNTER_LOCK.lock().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("library");
        let perm_1 = write_article(&root, "cap_perm_1", "19");
        let perm_2 = write_article(&root, "cap_perm_2", "18");
        let ok_1 = write_article(&root, "cap_ok_1", "17");
        let ok_2 = write_article(&root, "cap_ok_2", "16");
        let backend = super::super::Fullfold::open(&root).unwrap();
        for dir in [&perm_1, &perm_2, &ok_1, &ok_2] {
            let json = dir.join("item.json");
            fs::rename(&json, dir.join("item.json.bak")).unwrap();
        }
        backend.db().unwrap().clear_clip_cache_for_tests().unwrap();
        assert_eq!(backend.clip_images_backfill_step(10).unwrap().unreadable_articles, 4);
        fs::rename(&ok_1.join("item.json.bak"), &ok_1.join("item.json")).unwrap();
        fs::rename(&ok_2.join("item.json.bak"), &ok_2.join("item.json")).unwrap();

        // 前两步推进游标：队首 perm_1/perm_2 仍失败，随后恢复 ok_1/ok_2，再回绕到 perm_1。
        let first = backend.clip_images_retry_unreadable_step(2).unwrap();
        assert_eq!((first.processed_articles, first.added_entries), (2, 0));
        let second = backend.clip_images_retry_unreadable_step(2).unwrap();
        assert_eq!((second.processed_articles, second.added_entries), (2, 2));
        let wrapped = backend.clip_images_retry_unreadable_step(1).unwrap();
        assert_eq!((wrapped.processed_articles, wrapped.added_entries), (1, 0));
        fs::rename(&perm_2.join("item.json.bak"), &perm_2.join("item.json")).unwrap();

        // 自动增量刷新第一页（false）不得重置游标：下一次应接着命中 perm_2 而非回到 perm_1。
        let auto_page = backend.clip_images_page_with_reset(0, 10, false).unwrap();
        assert!(auto_page.total >= 2);
        let after_auto = backend.clip_images_retry_unreadable_step(1).unwrap();
        assert_eq!((after_auto.processed_articles, after_auto.added_entries), (1, 1));
        assert_eq!(after_auto.unreadable_articles, 1);
    }

}
