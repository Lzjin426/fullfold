//! Demo library query and mutation operations.

use std::collections::{BTreeMap, HashSet};

use super::*;
use super::builtin::IMAGES;

// ------------------------------------------------------------------ 查询语义

fn descendants(folders: &[DemoFolder], root: &str) -> Vec<String> {
    let mut out = vec![root.to_string()];
    let mut frontier = vec![root.to_string()];
    while let Some(pid) = frontier.pop() {
        for f in folders {
            if f.folder.parent.as_deref() == Some(pid.as_str()) {
                out.push(f.folder.id.clone());
                frontier.push(f.folder.id.clone());
            }
        }
    }
    out
}

/// 内置回退样本的列表缩略图伪路径：构建期把 1150px 原图缩到 <=360px WebP，
/// 列表卡片只解码轻量缩略图，快看/详情仍走 `original_path` 的原图。
/// `rel` 可以是 `showcase/xxx.webp` 或裸文件名，统一取 basename 换成 `.webp`。
fn builtin_thumb(rel: &str) -> PathBuf {
    let file = rel.rsplit('/').next().unwrap_or(rel);
    let stem = file.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(file);
    asset(&format!("showcase/thumbs/{stem}.webp"))
}

fn scope_ix(scope: ScopeFilter) -> usize { match scope { ScopeFilter::Gallery => 0, ScopeFilter::Clips => 1 } }

fn in_scope(item: &Item, scope: Option<ScopeFilter>) -> bool {
    match scope {
        None => true,
        Some(ScopeFilter::Gallery) => item.kind == ItemKind::Image,
        Some(ScopeFilter::Clips) => item.kind == ItemKind::Article,
    }
}

fn matches(item: &Item, filter: &Filter, folders: &[DemoFolder]) -> bool {
    let trashed = item.deleted_at.is_some();
    if filter.trashed != trashed {
        return false;
    }
    if !trashed {
        if filter.archived {
            if item.status != ItemStatus::Archived {
                return false;
            }
        } else if filter.inbox {
            if item.status != ItemStatus::Inbox {
                return false;
            }
        } else if item.status == ItemStatus::Archived {
            return false;
        }
    }
    if !in_scope(item, filter.scope) {
        return false;
    }
    if let Some(kind) = filter.kind
        && item.kind != kind
    {
        return false;
    }
    if let Some(orientation) = filter.orientation {
        let ok = match orientation {
            OrientationFilter::Landscape => item.width > item.height && item.width > 0,
            OrientationFilter::Portrait => item.height > item.width && item.height > 0,
        };
        if !ok {
            return false;
        }
    }
    if filter.favorite && !item.favorite {
        return false;
    }
    if let Some(rating) = filter.rating {
        let ok = match rating {
            crate::api::RatingFilter::Unrated => item.rating == 0,
            crate::api::RatingFilter::AtLeast(min) => item.rating >= min,
        };
        if !ok {
            return false;
        }
    }
    if filter.unread && item.read {
        return false;
    }
    if filter.has_highlights && item.highlights.is_empty() {
        return false;
    }
    if filter.uncategorized && !item.folders.is_empty() {
        return false;
    }
    if filter.untagged && !item.tags.is_empty() {
        return false;
    }
    if !filter.tags.is_empty() {
        let low: Vec<String> = item.tags.iter().map(|t| t.to_lowercase()).collect();
        if !filter.tags.iter().all(|t| low.contains(&t.to_lowercase())) {
            return false;
        }
    }
    if !filter.folders.is_empty() {
        let mut allowed: Vec<String> = Vec::new();
        for f in &filter.folders {
            allowed.extend(descendants(folders, f));
        }
        if !item.folders.iter().any(|f| allowed.contains(f)) {
            return false;
        }
    }
    if !filter.exts.is_empty() && !filter.exts.contains(&item.ext.to_lowercase()) {
        return false;
    }
    if !filter.colors.is_empty()
        && !filter
            .colors
            .iter()
            .any(|c| fullfold_core::color::palette_matches_query(&item.palette, c))
    {
        return false;
    }
    let text = filter.text.trim().to_lowercase();
    if !text.is_empty() {
        let hit = item.title.to_lowercase().contains(&text)
            || item.note.to_lowercase().contains(&text)
            || item.original_filename.to_lowercase().contains(&text)
            || item
                .excerpt
                .as_deref()
                .map(|e| e.to_lowercase().contains(&text))
                .unwrap_or(false)
            || item
                .author
                .as_deref()
                .map(|a| a.to_lowercase().contains(&text))
                .unwrap_or(false)
            || item.tags.iter().any(|t| t.to_lowercase().contains(&text))
            || item
                .source_url
                .as_deref()
                .map(|u| u.to_lowercase().contains(&text))
                .unwrap_or(false);
        if !hit {
            return false;
        }
    }
    true
}

fn summary(item: &Item) -> ItemSummary {
    ItemSummary {
        id: item.id.clone(),
        title: item.title.clone(),
        kind: item.kind,
        ext: item.ext.clone(),
        width: item.width,
        height: item.height,
        bytes: item.bytes,
        added_at: item.added_at,
        favorite: item.favorite,
        tags: item.tags.clone(),
        palette: item.palette.clone(),
        source_url: item.source_url.clone(),
        author: item.author.clone(),
        excerpt: item.excerpt.clone(),
        reading_min: item.reading_min,
        duration_ms: item.duration_ms,
        expected_bytes: None,
        platform: None,
        video_ready: false,
        read: item.read,
        highlight_count: item.highlights.len(),
        has_cover: item.cover.is_some(),
        site_icon: None,
        origin: None,
        rating: item.rating.min(5),
        is_live_photo: false,
        live_photo_video: None,
    }
}

impl Default for DemoBackend {
    fn default() -> Self { Self::new() }
}

impl Backend for DemoBackend {
    fn info(&self) -> LibraryInfo {
        self.info()
    }

    fn counts(&self) -> Result<Counts> {
        self.counts_for(None)
    }

    fn counts_for(&self, scope: Option<ScopeFilter>) -> Result<Counts> {
        let data = self.lock_data();
        let mut c = Counts::default();
        for item in data.items.iter().filter(|i| in_scope(i, scope)) {
            if item.deleted_at.is_some() {
                c.trashed += 1;
                continue;
            }
            if item.status != ItemStatus::Archived {
                c.all += 1;
                if item.favorite {
                    c.favorite += 1;
                }
                if item.folders.is_empty() {
                    c.uncategorized += 1;
                }
                if item.tags.is_empty() {
                    c.untagged += 1;
                }
                if !item.read {
                    c.unread += 1;
                }
                if !item.highlights.is_empty() {
                    c.highlighted += 1;
                }
            }
            if item.status == ItemStatus::Inbox {
                c.inbox += 1;
            }
            if item.status == ItemStatus::Archived {
                c.archived += 1;
            }
        }
        Ok(c)
    }

    fn query(&self, filter: &Filter, sort: Sort, offset: usize, limit: usize) -> Result<Page> {
        let data = self.lock_data();
        let mut matched: Vec<&Item> = data
            .items
            .iter()
            .filter(|i| matches(i, filter, &data.folders))
            .collect();
        matched.sort_by(|a, b| match sort {
            Sort::AddedDesc => b.added_at.cmp(&a.added_at),
            Sort::AddedAsc => a.added_at.cmp(&b.added_at),
            Sort::TitleAsc => a.title.cmp(&b.title),
            Sort::TitleDesc => b.title.cmp(&a.title),
            Sort::SizeDesc => b.bytes.cmp(&a.bytes),
            Sort::SizeAsc => a.bytes.cmp(&b.bytes),
        });
        let total = matched.len();
        let items = matched
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(summary)
            .collect();
        Ok(Page { items, total })
    }

    fn item(&self, id: &ItemId) -> Result<Item> {
        self.lock_data()
            .items
            .iter()
            .find(|i| &i.id == id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound(id.clone()))
    }

    fn exif(&self, id: &ItemId) -> Result<Exif> {
        let data = self.lock_data();
        let Some(item) = data.items.iter().find(|i| &i.id == id) else {
            return Err(CoreError::NotFound(id.clone()));
        };
        if item.kind != ItemKind::Image {
            return Ok(Exif::default());
        }
        let n: u64 = item
            .sha256
            .bytes()
            .filter(|b| b.is_ascii_hexdigit())
            .take(8)
            .fold(0, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u64));
        let cameras = [
            "SONY α7 IV",
            "FUJIFILM X-T5",
            "Canon EOS R6",
            "Apple iPhone 16 Pro",
        ];
        let lenses = [
            "FE 24-70mm F2.8 GM II",
            "XF 33mm F1.4 R LM WR",
            "RF 50mm F1.8 STM",
        ];
        Ok(Exif {
            camera: Some(cameras[(n % 4) as usize].to_string()),
            lens: Some(lenses[(n % 3) as usize].to_string()),
            taken_at: Some("2026-11".to_string()),
            iso: Some([100u32, 200, 400, 800][(n % 4) as usize]),
            aperture: Some(["f/1.8", "f/2.8", "f/4", "f/8"][(n % 4) as usize].to_string()),
            shutter: Some(["1/250 s", "1/500 s", "1/125 s"][(n % 3) as usize].to_string()),
            focal: Some(["24 mm", "35 mm", "50 mm"][(n % 3) as usize].to_string()),
        })
    }

    fn import(
        &self,
        sources: Vec<ImportSource>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<ImportReport> {
        let total = sources.len();
        progress(ImportProgress {
            done: 0,
            total,
            current: String::new(),
            duplicates: 0,
            failed: total,
        });
        Err(CoreError::Unsupported(
            crate::i18n::t("网页演示版不支持导入本地文件").to_string(),
        ))
    }

    fn save_capture(
        &self,
        _payload: &CapturePayload,
        _progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport> {
        Err(CoreError::Unsupported(
            "网页演示版不支持浏览器扩展捕获".to_string(),
        ))
    }

    fn article(&self, id: &ItemId) -> Result<ArticleDoc> {
        let data = self.lock_data();
        let markdown = data
            .markdown
            .get(id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        let snapshot = data.snapshots.get(id).cloned();
        Ok(ArticleDoc {
            // 网页演示没有磁盘文件；正文随 `text` 一起送达（wasm 后台据此读取）。
            markdown_path: PathBuf::from(format!("demo-assets/articles/{id}.md")),
            html_path: snapshot,
            text: markdown,
            quarantine: None,
        })
    }

    fn export_quiet(&self, _id: &ItemId) -> Result<QuietExport> {
        Err(CoreError::Unsupported(
            "网页演示版不支持导出到 Quiet".to_string(),
        ))
    }

    fn patch(&self, id: &ItemId, patch: &Patch) -> Result<Item> {
        let mut data = self.lock_data();
        let item = data
            .items
            .iter_mut()
            .find(|i| &i.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        // 先基于现有条目校验两类媒体标注；任一项非法则整个补丁失败且不改任何字段。
        let next_image_notes = patch
            .image_notes
            .as_ref()
            .map(|notes| {
                fullfold_core::media_notes::apply_image_notes_patch_restoring(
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
                fullfold_core::media_notes::apply_video_notes_patch_restoring(
                    &item.video_notes,
                    notes,
                    &patch.restored_video_note_ids,
                )
            })
            .transpose()?;
        if let Some(title) = &patch.title {
            item.title = title.clone();
        }
        if let Some(note) = &patch.note {
            item.note = note.clone();
        }
        if let Some(tags) = &patch.tags {
            item.tags = tags.iter().map(|t| t.to_lowercase()).collect();
            item.tags.sort();
            item.tags.dedup();
        }
        for tag in &patch.add_tags {
            let low = tag.to_lowercase();
            if !item.tags.contains(&low) {
                item.tags.push(low);
                item.tags.sort();
            }
        }
        for tag in &patch.remove_tags {
            let low = tag.to_lowercase();
            item.tags.retain(|t| t != &low);
        }
        if let Some(folders) = &patch.folders {
            item.folders = folders.clone();
        }
        for f in &patch.add_folders {
            if !item.folders.contains(f) {
                item.folders.push(f.clone());
            }
        }
        for f in &patch.remove_folders {
            item.folders.retain(|x| x != f);
        }
        if let Some(favorite) = patch.favorite {
            item.favorite = favorite;
        }
        if let Some(status) = patch.status {
            item.status = status;
        }
        if let Some(path) = &patch.source_path {
            item.source_path = if path.trim().is_empty() {
                None
            } else {
                Some(path.trim().to_string())
            };
        }
        if let Some(url) = &patch.source_url {
            item.source_url = if url.trim().is_empty() {
                None
            } else {
                Some(url.clone())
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
        if let Some(rating) = patch.rating {
            if rating > 5 {
                return Err(CoreError::Unsupported("评分必须在 0 到 5 之间".to_string()));
            }
            item.rating = rating;
        }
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
                        fullfold_core::config::typography::clamp_image_width_pct_u8(*pct),
                    )
                })
                .filter(|(dest, pct)| {
                    !dest.is_empty() && *pct < fullfold_core::config::typography::IMAGE_WIDTH_PCT_MAX
                })
                .collect();
        }
        if patch.clear_failed_images {
            item.failed_images.clear();
            item.failed_images_dismissed = true;
        }
        Ok(item.clone())
    }

    fn patch_many(&self, ids: &[ItemId], patch: &Patch) -> Result<()> {
        for id in ids {
            let _ = self.patch(id, patch)?;
        }
        Ok(())
    }

    fn trash(&self, ids: &[ItemId]) -> Result<()> {
        let mut data = self.lock_data();
        let now = now_ms();
        for id in ids {
            if let Some(item) = data.items.iter_mut().find(|i| &i.id == id) {
                item.deleted_at = Some(now);
            }
        }
        Ok(())
    }

    fn restore(&self, ids: &[ItemId]) -> Result<()> {
        for item in self.lock_data().items.iter_mut().filter(|i| ids.contains(&i.id)) {
            item.deleted_at = None;
        }
        Ok(())
    }

    fn purge(&self, ids: &[ItemId]) -> Result<usize> {
        Ok(self.purge_outcome(ids)?.deleted.len())
    }

    fn empty_trash(&self) -> Result<Vec<ItemId>> {
        Ok(self.empty_trash_outcome()?.deleted)
    }

    fn purge_outcome(&self, ids: &[ItemId]) -> Result<DeleteOutcome> {
        let mut data = self.lock_data();
        let deleted: Vec<ItemId> = data.items.iter()
            .filter(|i| ids.contains(&i.id) && i.deleted_at.is_some())
            .map(|i| i.id.clone()).collect();
        data.markdown.retain(|id, _| !deleted.contains(id));
        data.items.retain(|i| !(ids.contains(&i.id) && i.deleted_at.is_some()));
        Ok(DeleteOutcome { deleted, failed: 0, error: None })
    }

    fn disk_space_report(&self) -> Result<DiskSpaceReport> { Ok(super::storage_ops::report(&self.lock_data().items)) }
    fn safe_clean(&self) -> Result<SafeCleanOutcome> { Ok(SafeCleanOutcome::default()) }
    fn release_offline_videos(&self, targets: &[VideoReleaseTarget]) -> Result<VideoReleaseOutcome> { Ok(super::storage_ops::release(targets)) }

    fn trash_snapshot(&self) -> Result<crate::api::TrashSnapshot> { Ok(self.lock_data().items.iter().filter_map(|i| Some((i.id.clone(), (i.kind, i.deleted_at?)))).collect()) }

    fn purge_confirmed(&self, expected: &crate::api::TrashSnapshot) -> Result<Option<DeleteOutcome>> {
        let mut data = self.lock_data();
        let current: crate::api::TrashSnapshot = data.items.iter()
            .filter_map(|i| Some((i.id.clone(), (i.kind, i.deleted_at?)))).collect();
        if expected.is_empty() || &current != expected {
            return Ok(None);
        }
        data.items.retain(|i| !expected.contains_key(&i.id));
        data.markdown.retain(|id, _| !expected.contains_key(id));
        Ok(Some(DeleteOutcome { deleted: current.into_keys().collect(), ..Default::default() }))
    }

    fn empty_trash_outcome(&self) -> Result<DeleteOutcome> { self.purge_outcome(&self.trash_snapshot()?.into_keys().collect::<Vec<_>>()) }

    fn tags(&self) -> Result<Vec<TagCount>> {
        self.tags_for(None)
    }

    fn tags_for(&self, scope: Option<ScopeFilter>) -> Result<Vec<TagCount>> {
        let data = self.lock_data();
        let mut map: BTreeMap<String, usize> = BTreeMap::new();
        for item in data
            .items
            .iter()
            .filter(|i| i.deleted_at.is_none() && in_scope(i, scope))
        {
            for tag in &item.tags {
                *map.entry(tag.clone()).or_insert(0) += 1;
            }
        }
        if let Some(scope) = scope {
            for tag in &data.extra_tags[scope_ix(scope)] {
                map.entry(tag.clone()).or_insert(0);
            }
        }
        let mut list: Vec<TagCount> = map
            .into_iter()
            .map(|(name, count)| demo_tag_count_with_style(&data, name, count))
            .collect();
        list.sort_by(|a, b| b.count.cmp(&a.count).then(a.name.cmp(&b.name)));
        Ok(list)
    }

    fn create_tag(&self, name: &str, scope: ScopeFilter) -> Result<String> {
        let normalized = name.trim_start_matches('#').trim().to_lowercase();
        if normalized.is_empty() {
            return Err(CoreError::Unsupported(crate::i18n::t("标签名不能为空").to_string()));
        }
        let mut data = self.lock_data();
        let list = &mut data.extra_tags[scope_ix(scope)];
        if !list.contains(&normalized) {
            list.push(normalized.clone());
        }
        Ok(normalized)
    }

    fn delete_tag(&self, name: &str, scope: ScopeFilter) -> Result<()> {
        let low = name.to_lowercase();
        let mut data = self.lock_data();
        data.extra_tags[scope_ix(scope)].retain(|t| t != &low);
        for item in data.items.iter_mut().filter(|i| in_scope(i, Some(scope))) {
            item.tags.retain(|t| t != &low);
        }
        Ok(())
    }

    fn folders(&self) -> Result<Vec<Folder>> {
        self.folders_for(None)
    }

    fn folders_for(&self, scope: Option<ScopeFilter>) -> Result<Vec<Folder>> {
        let data = self.lock_data();
        let mut out: Vec<Folder> = data
            .folders
            .iter()
            .filter(|f| scope.map(|s| f.scope == s).unwrap_or(true))
            .map(|f| {
                let subtree = descendants(&data.folders, &f.folder.id);
                let count = data
                    .items
                    .iter()
                    .filter(|i| {
                        i.deleted_at.is_none()
                            && in_scope(i, Some(f.scope))
                            && i.folders.iter().any(|id| subtree.contains(id))
                    })
                    .count();
                Folder {
                    item_count: count,
                    ..f.folder.clone()
                }
            })
            .collect();
        out.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(out)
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
        let name = name.trim();
        if name.is_empty() {
            return Err(CoreError::Unsupported("文件夹名不能为空".to_string()));
        }
        let mut data = self.lock_data();
        let scope = parent
            .and_then(|pid| data.folders.iter().find(|f| &f.folder.id == pid))
            .map(|f| f.scope)
            .unwrap_or(scope);
        let id = format!("fld_web_{}", data.next_folder);
        data.next_folder += 1;
        let folder = Folder {
            id,
            name: name.to_string(),
            parent: parent.cloned(),
            color: None, icon: None,
            item_count: 0,
        };
        data.folders.push(DemoFolder {
            folder: folder.clone(),
            scope,
        });
        Ok(folder)
    }

    fn rename_folder(&self, id: &FolderId, name: &str) -> Result<Folder> {
        let mut data = self.lock_data();
        let folder = data
            .folders
            .iter_mut()
            .find(|f| &f.folder.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        folder.folder.name = name.trim().to_string();
        Ok(folder.folder.clone())
    }

    fn set_folder_color(&self, id: &FolderId, color: Option<&str>) -> Result<Folder> {
        let color = normalize_folder_color(color)?;
        let mut data = self.lock_data();
        let folder = data
            .folders
            .iter_mut()
            .find(|f| &f.folder.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        folder.folder.color = color;
        Ok(folder.folder.clone())
    }

    fn set_folder_style(&self, id: &FolderId, icon: Option<&IconSpec>, color: Option<&str>) -> Result<Folder> { super::style::set_folder_style(&mut self.lock_data(), id, icon, color) }
    fn set_tag_style(&self, name: &str, _scope: ScopeFilter, icon: Option<&IconSpec>, color: Option<&str>) -> Result<()> { super::style::set_tag_style(&mut self.lock_data(), name, icon, color) }

    fn delete_folder(&self, id: &FolderId) -> Result<()> {
        let mut data = self.lock_data();
        // 只删文件夹本身及其空子文件夹；条目保留，只解除归属。
        let mut doomed = vec![id.clone()];
        let mut frontier = vec![id.clone()];
        while let Some(pid) = frontier.pop() {
            for f in &data.folders {
                if f.folder.parent.as_deref() == Some(pid.as_str()) {
                    doomed.push(f.folder.id.clone());
                    frontier.push(f.folder.id.clone());
                }
            }
        }
        data.folders.retain(|f| !doomed.contains(&f.folder.id));
        for item in data.items.iter_mut() {
            item.folders.retain(|f| !doomed.contains(f));
        }
        Ok(())
    }

    fn move_folder(&self, id: &FolderId, new_parent: Option<&FolderId>) -> Result<Folder> {
        let mut data = self.lock_data();
        let folder = data
            .folders
            .iter_mut()
            .find(|f| &f.folder.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        folder.folder.parent = new_parent.cloned();
        Ok(folder.folder.clone())
    }

    fn thumbnail(&self, id: &ItemId, _px: u32) -> Result<PathBuf> {
        let data = self.lock_data();
        let item = data
            .items
            .iter()
            .find(|i| &i.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        if let Some(file) = data
            .thumb_files
            .get(&item.id)
            .or_else(|| data.asset_files.get(&item.id))
        {
            return Ok(file.clone());
        }
        if let Some(cover) = &item.cover {
            // 内置文章封面同样走构建期 360px 缩略图；外置素材库的封面已在
            // `thumb_files` 命中，这里只处理 `showcase/` 根目录的内置封面/插图。
            if let Some(rel) = cover.strip_prefix(PREFIX)
                && rel.starts_with("showcase/")
                && !rel.starts_with("showcase/clips/")
            {
                return Ok(builtin_thumb(rel));
            }
            return Ok(PathBuf::from(cover));
        }
        let file = IMAGES
            .iter()
            .find(|s| s.title == item.title)
            .map(|s| s.file)
            .or_else(|| {
                // 演示库图片的 original_filename 就是静态包文件名。
                IMAGES
                    .iter()
                    .find(|s| s.file == item.original_filename)
                    .map(|s| s.file)
            })
            .ok_or_else(|| CoreError::Unsupported(crate::i18n::t("演示条目没有缩略图").to_string()))?;
        Ok(builtin_thumb(&format!("showcase/{file}")))
    }

    fn original_path(&self, id: &ItemId) -> Result<PathBuf> {
        let data = self.lock_data();
        let item = data
            .items
            .iter()
            .find(|i| &i.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        if let Some(file) = data.asset_files.get(&item.id) {
            return Ok(file.clone());
        }
        if let Some(cover) = &item.cover {
            return Ok(PathBuf::from(cover));
        }
        let file = IMAGES
            .iter()
            .find(|s| s.file == item.original_filename)
            .map(|s| s.file)
            .ok_or_else(|| CoreError::Unsupported(crate::i18n::t("演示条目没有原图").to_string()))?;
        Ok(asset(&format!("showcase/{file}")))
    }

    fn rescan(&self, progress: &mut dyn FnMut(ImportProgress)) -> Result<()> {
        let data = self.lock_data();
        let total = data.items.len();
        progress(ImportProgress {
            done: total,
            total,
            current: String::new(),
            duplicates: 0,
            failed: 0,
        });
        Ok(())
    }
}
