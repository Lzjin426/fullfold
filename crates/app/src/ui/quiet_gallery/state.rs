//! Quiet gallery state.

use super::*;

impl AppView {
    pub(crate) fn quiet_gallery_active(&self) -> bool {
        self.space == AppSpace::Gallery && matches!(self.navigation.nav, NavSel::QuietRepo(_))
    }

    /// 当前导航指向的仓库（不在 Quiet 仓库视图或仓库已被移除时为 None）。
    pub(crate) fn active_quiet_repo(&self) -> Option<&QuietRepo> {
        let NavSel::QuietRepo(id) = &self.navigation.nav else {
            return None;
        };
        self.quiet.repos.iter().find(|repo| &repo.id == id)
    }

    /// 进入某个仓库 / 手动刷新后走这里：后台增量扫描该仓库（只读，缓存可随时重建）。
    ///
    /// 结果只落到发起请求的仓库：用户切走后返回的旧结果由调用方丢弃。
    pub(crate) fn request_quiet_repo_scan(&mut self, repo_id: &str) {
        let Some(repo) = self
            .quiet.repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .cloned()
        else {
            self.quiet.phase = QuietGalleryPhase::Hidden;
            self.quiet.root = None;
            self.quiet.pending = false;
            self.quiet.loaded_repo = None;
            self.quiet.flat = Rc::new(Vec::new());
            return;
        };
        if self.lib.is_none() || self.is_fake {
            self.quiet.phase = QuietGalleryPhase::Hidden;
            self.quiet.root = None;
            self.quiet.pending = false;
            return;
        }
        // 同一仓库已有结果时保留画面（刷新不闪空态）；切换仓库先回到加载态。
        if self.quiet.loaded_repo.as_deref() != Some(repo_id)
            || !matches!(self.quiet.phase, QuietGalleryPhase::Ready(_))
        {
            self.quiet.phase = QuietGalleryPhase::Loading;
        }
        self.quiet.pending = true;
        self.quiet.loaded_repo = Some(repo_id.to_string());
        self.quiet.scan_progress = None;
        let Some(lib) = &self.lib else {
            return;
        };
        let cache = fullfold_core::meta_dir(&lib.root)
            .join("cache")
            .join(quiet_repo_cache_name(repo_id));
        // 同一时刻只保留一条扫描：新请求先取消还在跑的旧任务。
        self.quiet.cancel_auto = false;
        self.cancel_quiet_scan();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.quiet.scan_cancel = Some((repo_id.to_string(), cancel.clone()));
        self.bg.send(Job::QuietGalleryScan {
            repo_id: repo_id.to_string(),
            root: PathBuf::from(&repo.path),
            cache,
            cancel,
        });
    }

    /// 取消正在进行（或排队中）的 Quiet 扫描；已完成的画面保留。
    pub(crate) fn cancel_quiet_scan(&mut self) {
        if let Some((_, flag)) = self.quiet.scan_cancel.take() {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.quiet.scan_progress = None;
    }

    /// 平铺顺序图片 → 所属文档（rel → 文档相对路径），只读信息栏与灯箱菜单用。
    pub(crate) fn rebuild_quiet_owners(&mut self, gallery: &QuietGallery) {
        let mut owners = HashMap::new();
        for group in &gallery.groups {
            for image in &group.images {
                owners
                    .entry(image.rel.clone())
                    .or_insert_with(|| group.doc_rel.clone());
            }
        }
        self.quiet.owners = owners;
    }

    /// 扫描结果落地：重建平铺模型、复位滚动，侧栏计数与失联态随之更新。
    pub(crate) fn apply_quiet_gallery_scan(
        &mut self,
        repo_id: String,
        result: std::result::Result<crate::bg::QuietGalleryOutcome, String>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 用户已切到别的仓库：旧结果直接丢弃，避免串库。
        if self.quiet.loaded_repo.as_deref() != Some(repo_id.as_str()) {
            return;
        }
        self.quiet.pending = false;
        self.quiet.scan_cancel = None;
        self.quiet.scan_progress = None;
        match result {
            Ok(outcome) => {
                if let Some(repo) = self.quiet.repos.iter_mut().find(|r| r.id == repo_id) {
                    repo.available = true;
                }
                self.quiet.repo_counts
                    .insert(repo_id.clone(), outcome.gallery.total_images);
                self.quiet.root = Some(outcome.root);
                self.quiet.flat = Rc::new(flatten_quiet_images(&outcome.gallery));
                self.rebuild_quiet_owners(&outcome.gallery);
                self.quiet.phase = QuietGalleryPhase::Ready(outcome.gallery);
                self.quiet.scan_ms = outcome.scan_ms;
                self.quiet.cache_used = outcome.cache_used;
                // 每次扫描落地都清一次缩略图缓存：Quiet 侧图片被替换后手动刷新能立即生效
                //（缓存键不带 mtime，靠清理避免同会话显示旧图）。
                self.quiet.thumbs.clear();
                self.quiet.epoch += 1;
                self.quiet.layout_key = (0, 0, self.quiet.epoch, 0);
                self.quiet.scroll.set_offset(point(px(0.), px(0.)));
            }
            Err(message) => {
                // 目录被移动/删除：侧栏行转为失联态，可右键移除引用。
                if let Some(repo) = self.quiet.repos.iter_mut().find(|r| r.id == repo_id) {
                    repo.available = quiet_repo_available(&repo.path);
                }
                self.quiet.root = None;
                self.quiet.flat = Rc::new(Vec::new());
                self.quiet.phase = QuietGalleryPhase::Error(message);
                self.quiet.epoch += 1;
                self.quiet.layout_key = (0, 0, self.quiet.epoch, 0);
            }
        }
        cx.notify();
    }

    /// 缩略图到达 / 失败后重绘，并把排队请求补进空出的后台槽位。
    pub(crate) fn apply_quiet_thumb(
        &mut self,
        source: PathBuf,
        px: u32,
        path: std::result::Result<PathBuf, String>,
        cx: &mut Context<Self>,
    ) {
        match path {
            Ok(p) => self.quiet.thumbs.insert((source, px), p),
            Err(_) => self.quiet.thumbs.mark_failed((source, px)),
        }
        self.quiet.thumbs.pump(&self.bg);
        cx.notify();
    }

    /// 「导入到图库」：走既有外部文件导入管线；`None` 目标 = 收件箱。
    pub(crate) fn import_quiet_image(
        &mut self,
        abs: PathBuf,
        folder: Option<FolderId>,
        cx: &mut Context<Self>,
    ) {
        if self.lib.is_none() {
            return;
        }
        self.start_import_into(vec![crate::api::ImportSource::Paths(vec![abs])], folder);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    pub(super) fn sync_quiet_layout(&mut self) {
        let mode = match self.navigation.view_mode {
            ViewMode::Waterfall => 0u8,
            ViewMode::Rows => 1u8,
            ViewMode::List => 2u8,
        };
        let (_, cols, tile_w) = quiet_layout_metrics(self.collection.content_w, mode, self.navigation.tile_scale);
        let key = (mode, cols, self.quiet.epoch, (tile_w * 2.0) as u32);
        if self.quiet.layout_key == key {
            return;
        }
        self.quiet.layout_key = key;
        let total = self.quiet.flat.len();
        let rows: Vec<QuietFlatRow> = if mode >= 2 {
            (0..total).map(|i| QuietFlatRow { start: i }).collect()
        } else {
            build_flat_rows(total, cols)
        };
        let sizes: Vec<Size<Pixels>> = match mode {
            2 => rows
                .iter()
                .map(|_| size(px(self.collection.content_w), px(QUIET_LIST_ROW_H)))
                .collect(),
            1 => {
                let row_h = quiet_row_tile_h(self.navigation.tile_scale);
                rows.iter()
                    .map(|_| size(px(self.collection.content_w), px(row_h + QUIET_CARD_GAP)))
                    .collect()
            }
            _ => rows
                .iter()
                .map(|_| size(px(self.collection.content_w), px(tile_w + QUIET_CARD_GAP)))
                .collect(),
        };
        self.quiet.rows = Rc::new(rows);
        self.quiet.sizes = Rc::new(sizes);
    }
}
