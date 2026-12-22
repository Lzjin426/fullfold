//! Backend operations for the in-memory demo library.

use super::*;

impl Backend for FakeBackend {
    fn info(&self) -> LibraryInfo {
        self.info.clone()
    }

    fn counts(&self) -> Result<Counts> {
        let data = self.data.lock().unwrap();
        let mut counts = Counts::default();
        for item in &data.items {
            if item.deleted_at.is_some() {
                counts.trashed += 1;
                continue;
            }
            counts.all += 1;
            if item.favorite {
                counts.favorite += 1;
            }
            if item.folders.is_empty() {
                counts.uncategorized += 1;
            }
            if item.tags.is_empty() {
                counts.untagged += 1;
            }
        }
        Ok(counts)
    }

    fn query(&self, filter: &Filter, sort: Sort, offset: usize, limit: usize) -> Result<Page> {
        let data = self.data.lock().unwrap();
        let mut matched: Vec<&Item> = data
            .items
            .iter()
            .filter(|i| Self::matches(i, filter, &data.folders))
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
            .map(|i| ItemSummary {
                id: i.id.clone(),
                title: i.title.clone(),
                kind: i.kind,
                ext: i.ext.clone(),
                width: i.width,
                height: i.height,
                bytes: i.bytes,
                added_at: i.added_at,
                favorite: i.favorite,
                tags: i.tags.clone(),
                palette: i.palette.clone(),
                source_url: i.source_url.clone(),
                author: i.author.clone(),
                excerpt: i.excerpt.clone(),
                reading_min: i.reading_min,
                duration_ms: i.duration_ms,
                expected_bytes: None,
                read: i.read,
                highlight_count: i.highlights.len(),
                has_cover: i.cover.is_some(),
                platform: None,
                video_ready: false,
                site_icon: i
                    .site_icon
                    .as_ref()
                    .map(|_| {
                        // 假数据没有真实图库，用仓库内图标演示「有站点图标」状态。
                        PathBuf::from(concat!(
                            env!("CARGO_MANIFEST_DIR"),
                            "/../../assets/icons/fullfold-512.png"
                        ))
                    })
                    .filter(|path| path.is_file()),
                origin: None,
                rating: i.rating.min(5),
                is_live_photo: i.is_live_photo,
                live_photo_video: i.live_photo_video.clone(),
            })
            .collect();
        Ok(Page { items, total })
    }

    fn source_paths_with_prefix(&self, prefix: &str) -> Result<Vec<String>> {
        if prefix.is_empty() {
            return Ok(Vec::new());
        }
        let data = self.data.lock().unwrap();
        let mut seen = std::collections::HashSet::new();
        Ok(data
            .items
            .iter()
            .filter(|i| i.deleted_at.is_none())
            .filter_map(|i| i.source_path.as_ref())
            .filter(|p| p.starts_with(prefix) && seen.insert((*p).clone()))
            .cloned()
            .collect())
    }

    fn item(&self, id: &ItemId) -> Result<Item> {
        let data = self.data.lock().unwrap();
        data.items
            .iter()
            .find(|i| &i.id == id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound(id.clone()))
    }

    fn exif(&self, id: &ItemId) -> Result<Exif> {
        let data = self.data.lock().unwrap();
        let item = data
            .items
            .iter()
            .find(|i| &i.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        // 用 id 哈希做确定性分布：约六成素材有 EXIF。
        let mut rng = Rng::new(0xA5A5_0000 ^ (item.added_at as u64) ^ (item.bytes & 0xFFFF));
        if !rng.chance(60) {
            return Ok(Exif::default());
        }
        let cameras = ["SONY α7 IV", "FUJIFILM X-T5", "Canon EOS R6", "NIKON Z f", "Apple iPhone 16 Pro"];
        let lenses = ["FE 24-70mm F2.8 GM II", "XF 33mm F1.4 R LM WR", "RF 50mm F1.8 STM", "NIKKOR Z 40mm F2"];
        let (y, m, d, hh, mm) = civil_from_ms(item.added_at);
        Ok(Exif {
            camera: Some(cameras[rng.below(cameras.len())].to_string()),
            lens: Some(lenses[rng.below(lenses.len())].to_string()),
            taken_at: Some(format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}")),
            iso: Some(*[100u32, 200, 400, 800, 1600].get(rng.below(5)).unwrap()),
            aperture: Some(["f/1.4", "f/1.8", "f/2.8", "f/4", "f/8"][rng.below(5)].to_string()),
            shutter: Some(["1/250 s", "1/500 s", "1/125 s", "1/60 s", "1/1000 s"][rng.below(5)].to_string()),
            focal: Some(["24 mm", "35 mm", "50 mm", "85 mm", "135 mm"][rng.below(5)].to_string()),
        })
    }

    fn import(
        &self,
        sources: Vec<ImportSource>,
        progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<ImportReport> {
        let total = sources.len();
        let mut report = ImportReport::default();
        for (i, mut source) in sources.into_iter().enumerate() {
            let mut explicit_src = None;
            loop {
                match source {
                    ImportSource::WithSourcePath { inner, source_path } => {
                        explicit_src = Some(source_path);
                        source = *inner;
                    }
                    ImportSource::WithLiveVideo { inner, .. } => {
                        source = *inner;
                    }
                    other => {
                        source = other;
                        break;
                    }
                }
            }
            let filename = match source {
                ImportSource::Paths(paths) => {
                    paths.first().map(|p| {
                        p.file_name()
                            .map(|f| f.to_string_lossy().to_string())
                            .unwrap_or_else(|| "unknown".into())
                    })
                }
                ImportSource::Bytes { filename, .. } => Some(filename),
                ImportSource::TaggedPath { path, .. } => Some(if path
                    .file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_default()
                    .is_empty()
                {
                    "image".into()
                } else {
                    path.file_name()
                        .map(|f| f.to_string_lossy().to_string())
                        .unwrap_or_else(|| "image".into())
                }),
                ImportSource::LocalVideo { filename, path, .. } => Some(if filename.trim().is_empty() {
                    path.file_name()
                        .map(|f| f.to_string_lossy().to_string())
                        .unwrap_or_else(|| "video.mp4".into())
                } else {
                    filename
                }),
                ImportSource::WithSourcePath { .. } | ImportSource::WithLiveVideo { .. } => None,
            };
            match filename {
                Some(name) => {
                    let n = self.add_fake_items(1);
                    if let Some(src) = explicit_src
                        && n > 0
                    {
                        let mut data = self.data.lock().unwrap();
                        if let Some(last) = data.items.last_mut() {
                            last.source_path = Some(src);
                        }
                    }
                    let _ = name;
                    report.imported += n;
                }
                None => report
                    .failed
                    .push(("<empty>".into(), crate::i18n::t("FakeBackend 不支持").into())),
            }
            progress(ImportProgress {
                done: i + 1,
                total,
                current: String::new(),
                duplicates: report.duplicates,
                failed: report.failed.len(),
            });
        }
        Ok(report)
    }

    fn patch(&self, id: &ItemId, patch: &Patch) -> Result<Item> {
        let mut data = self.data.lock().unwrap();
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
        for t in &patch.add_tags {
            let t = t.to_lowercase();
            if !item.tags.contains(&t) {
                item.tags.push(t);
            }
        }
        item.tags.retain(|t| !patch.remove_tags.iter().any(|r| r.to_lowercase() == *t));
        if let Some(folders) = &patch.folders {
            item.folders = folders.clone();
        } else {
            if !patch.remove_folders.is_empty() {
                item.folders.retain(|f| !patch.remove_folders.contains(f));
            }
            for f in &patch.add_folders {
                if !item.folders.contains(f) {
                    item.folders.push(f.clone());
                }
            }
        }
        // 与核心层一致：收件箱条目入夹即整理。
        let moved_into_folder = patch
            .folders
            .as_ref()
            .is_some_and(|folders| !folders.is_empty())
            || !patch.add_folders.is_empty();
        if moved_into_folder && patch.status.is_none() && item.status == ItemStatus::Inbox {
            item.status = ItemStatus::Filed;
        }
        if let Some(status) = patch.status {
            item.status = status;
        }
        if let Some(favorite) = patch.favorite {
            item.favorite = favorite;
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
                Some(trimmed.to_string())
            };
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
        if patch.clear_failed_images {
            item.failed_images.clear();
            item.failed_images_dismissed = true;
        }
        Ok(item.clone())
    }

    fn patch_many(&self, ids: &[ItemId], patch: &Patch) -> Result<()> {
        for id in ids {
            self.patch(id, patch)?;
        }
        Ok(())
    }

    fn trash(&self, ids: &[ItemId]) -> Result<()> {
        let mut data = self.data.lock().unwrap();
        let now = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        for item in data.items.iter_mut() {
            if ids.contains(&item.id) && item.deleted_at.is_none() {
                item.deleted_at = Some(now);
            }
        }
        Ok(())
    }

    fn restore(&self, ids: &[ItemId]) -> Result<()> {
        let mut data = self.data.lock().unwrap();
        for item in data.items.iter_mut() {
            if ids.contains(&item.id) {
                item.deleted_at = None;
            }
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
        let mut data = self.data.lock().unwrap();
        let deleted: Vec<ItemId> = data
            .items
            .iter()
            .filter(|i| i.deleted_at.is_some() && ids.contains(&i.id))
            .map(|i| i.id.clone())
            .collect();
        data.items
            .retain(|i| !(i.deleted_at.is_some() && ids.contains(&i.id)));
        Ok(DeleteOutcome { deleted, failed: 0, error: None })
    }

    fn disk_space_report(&self) -> Result<DiskSpaceReport> {
        let data = self.data.lock().unwrap();
        let mut report = DiskSpaceReport::default();
        for item in &data.items {
            if item.deleted_at.is_some() {
                report.trash_count += 1;
                report.trash_bytes = report.trash_bytes.saturating_add(item.bytes);
                continue;
            }
            match item.kind {
                ItemKind::Article => {
                    report.web_clip_bytes = report.web_clip_bytes.saturating_add(item.bytes);
                }
                ItemKind::Video => {
                    report.clipped_video_bytes =
                        report.clipped_video_bytes.saturating_add(item.bytes);
                }
                ItemKind::Image => {
                    let is_local = item.source_path.is_some() || item.source_url.is_none();
                    if is_local {
                        report.local_images_bytes =
                            report.local_images_bytes.saturating_add(item.bytes);
                    } else {
                        report.web_clip_bytes = report.web_clip_bytes.saturating_add(item.bytes);
                    }
                }
            }
        }
        report.total_bytes = report
            .clipped_video_bytes
            .saturating_add(report.web_clip_bytes)
            .saturating_add(report.local_images_bytes)
            .saturating_add(report.external_cache_bytes)
            .saturating_add(report.redundant_cache_bytes)
            .saturating_add(report.library_thumbs_bytes)
            .saturating_add(report.library_records_bytes);
        Ok(report)
    }

    fn safe_clean(&self) -> Result<SafeCleanOutcome> {
        Ok(SafeCleanOutcome::default())
    }

    fn release_offline_videos(&self, targets: &[VideoReleaseTarget]) -> Result<VideoReleaseOutcome> {
        Ok(VideoReleaseOutcome {
            skipped_ineligible: targets.len(),
            ..Default::default()
        })
    }

    fn trash_snapshot(&self) -> Result<crate::api::TrashSnapshot> {
        Ok(self.data.lock().unwrap().items.iter()
            .filter_map(|i| Some((i.id.clone(), (i.kind, i.deleted_at?)))).collect())
    }

    fn purge_confirmed(&self, expected: &crate::api::TrashSnapshot) -> Result<Option<DeleteOutcome>> {
        let mut data = self.data.lock().unwrap();
        let current: crate::api::TrashSnapshot = data.items.iter()
            .filter_map(|i| Some((i.id.clone(), (i.kind, i.deleted_at?)))).collect();
        if expected.is_empty() || &current != expected {
            return Ok(None);
        }
        data.items.retain(|i| !expected.contains_key(&i.id));

        Ok(Some(DeleteOutcome { deleted: current.into_keys().collect(), ..Default::default() }))
    }

    fn empty_trash_outcome(&self) -> Result<DeleteOutcome> {
        self.purge_outcome(&self.trash_snapshot()?.into_keys().collect::<Vec<_>>())
    }

    fn tags(&self) -> Result<Vec<TagCount>> {
        let data = self.data.lock().unwrap();
        let mut map: std::collections::BTreeMap<String, usize> = Default::default();
        for item in &data.items {
            if item.deleted_at.is_some() {
                continue;
            }
            for t in &item.tags {
                *map.entry(t.clone()).or_insert(0) += 1;
            }
        }
        let mut v: Vec<TagCount> = map
            .into_iter()
            .map(|(name, count)| {
                let style = data.tag_styles.get(&name);
                TagCount {
                    name,
                    count,
                    icon: style.and_then(|(icon, _)| icon.clone()),
                    color: style.and_then(|(_, color)| color.clone()),
                }
            })
            .collect();
        v.sort_by(|a, b| b.count.cmp(&a.count).then(a.name.cmp(&b.name)));
        Ok(v)
    }

    fn folders(&self) -> Result<Vec<Folder>> {
        let data = self.data.lock().unwrap();
        let mut folders = data.folders.clone();
        for f in folders.iter_mut() {
            f.item_count = data
                .items
                .iter()
                .filter(|i| i.deleted_at.is_none() && i.folders.contains(&f.id))
                .count();
        }
        Ok(folders)
    }

    fn create_folder(&self, name: &str, parent: Option<&FolderId>) -> Result<Folder> {
        let mut data = self.data.lock().unwrap();
        let id = format!("fld_{:02}", data.next_folder);
        data.next_folder += 1;
        let folder = Folder {
            id,
            name: name.to_string(),
            parent: parent.cloned(),
            color: None,
            icon: None,
            item_count: 0,
        };
        data.folders.push(folder.clone());
        Ok(folder)
    }

    fn rename_folder(&self, id: &FolderId, name: &str) -> Result<Folder> {
        let mut data = self.data.lock().unwrap();
        let folder = data
            .folders
            .iter_mut()
            .find(|f| &f.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        folder.name = name.to_string();
        Ok(folder.clone())
    }

    fn set_folder_color(&self, id: &FolderId, color: Option<&str>) -> Result<Folder> {
        let color = normalize_folder_color(color)?;
        let mut data = self.data.lock().unwrap();
        let folder = data
            .folders
            .iter_mut()
            .find(|f| &f.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        folder.color = color;
        Ok(folder.clone())
    }

    fn set_folder_style(
        &self,
        id: &FolderId,
        icon: Option<&IconSpec>,
        color: Option<&str>,
    ) -> Result<Folder> {
        let icon = normalize_icon_spec(icon)?;
        let color = normalize_folder_color(color)?;
        let mut data = self.data.lock().unwrap();
        let folder = data
            .folders
            .iter_mut()
            .find(|f| &f.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        folder.icon = icon;
        folder.color = color;
        Ok(folder.clone())
    }

    fn set_tag_style(
        &self,
        name: &str,
        _scope: ScopeFilter,
        icon: Option<&IconSpec>,
        color: Option<&str>,
    ) -> Result<()> {
        let normalized = normalize_tag_name(name)
            .ok_or_else(|| CoreError::Unsupported("标签名不能为空".to_string()))?;
        let icon = normalize_icon_spec(icon)?;
        let color = normalize_tag_color(color)?;
        let mut data = self.data.lock().unwrap();
        if icon.is_none() && color.is_none() {
            data.tag_styles.remove(&normalized);
        } else {
            data.tag_styles.insert(normalized, (icon, color));
        }
        Ok(())
    }

    fn delete_folder(&self, id: &FolderId) -> Result<()> {
        let mut data = self.data.lock().unwrap();
        data.folders.retain(|f| &f.id != id);
        for item in data.items.iter_mut() {
            item.folders.retain(|f| f != id);
        }
        Ok(())
    }

    fn move_folder(&self, id: &FolderId, new_parent: Option<&FolderId>) -> Result<Folder> {
        let mut data = self.data.lock().unwrap();
        let folder = data
            .folders
            .iter_mut()
            .find(|f| &f.id == id)
            .ok_or_else(|| CoreError::NotFound(id.clone()))?;
        folder.parent = new_parent.cloned();
        Ok(folder.clone())
    }

    fn thumbnail(&self, _id: &ItemId, _px: u32) -> Result<PathBuf> {
        Err(CoreError::Unsupported(crate::i18n::t("FakeBackend 不生成缩略图").into()))
    }

    fn original_path(&self, _id: &ItemId) -> Result<PathBuf> {
        Err(CoreError::Unsupported(crate::i18n::t("FakeBackend 无本地原图文件").into()))
    }

    fn rescan(&self, progress: &mut dyn FnMut(ImportProgress)) -> Result<()> {
        let data = self.data.lock().unwrap();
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

    fn save_capture(
        &self,
        _payload: &CapturePayload,
        _progress: &mut dyn FnMut(ImportProgress),
    ) -> Result<CaptureReport> {
        Err(CoreError::Unsupported(
            crate::i18n::t("FakeBackend 不支持浏览器捕获").into(),
        ))
    }

    fn article(&self, _id: &ItemId) -> Result<ArticleDoc> {
        Err(CoreError::Unsupported(
            crate::i18n::t("FakeBackend 不支持文章").into(),
        ))
    }

    fn export_quiet(&self, _id: &ItemId) -> Result<QuietExport> {
        Err(CoreError::Unsupported(
            crate::i18n::t("FakeBackend 不支持 Quiet 导出").into(),
        ))
    }
}
