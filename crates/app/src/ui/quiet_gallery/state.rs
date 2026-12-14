//! Quiet gallery state.

use super::*;
use crate::api::FolderId;
use crate::{AppSpace, Job, MarqueeDrag, MarqueeState, NavSel, ViewMode, BOTTOM_SAFE_H, MASONRY_BAND, TOP_SAFE_H};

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
            .quiet
            .repos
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
            || !matches!(
                self.quiet.phase,
                QuietGalleryPhase::Ready(_) | QuietGalleryPhase::Paused
            )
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
        // Obsidian 每次扫描前重新解析默认附件目录：目录被移动/删除时自动回退整库，
        // 不把过期子目录写进设置，也不碰库里的任何文件。
        let scan_root = match repo.kind {
            fullfold_core::config::settings::ExternalRepoKind::Obsidian => {
                fullfold_core::external_source::obsidian_scan_root(Path::new(&repo.path))
            }
            _ => PathBuf::from(&repo.path),
        };
        self.bg.send(Job::QuietGalleryScan {
            repo_id: repo_id.to_string(),
            root: scan_root,
            cache,
            kind: repo.kind,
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

    /// 用户手动点「取消扫描」：进入专属「已暂停」态，而不是误报没有仓库。
    pub(crate) fn pause_quiet_scan(&mut self) {
        self.quiet.cancel_auto = false;
        self.cancel_quiet_scan();
        self.quiet.pending = false;
        self.quiet.phase = QuietGalleryPhase::Paused;
    }

    /// 平铺顺序图片 → 所属文档（rel → 文档相对路径），只读信息栏与菜单用。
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
                self.quiet
                    .repo_counts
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
                self.quiet.clamp_selection();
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
                self.quiet.selection.clear();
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

    /// 批量「导入所选 N 张到图库」：一次任务导入，仍走同一套去重与进度。
    pub(crate) fn import_quiet_selection(
        &mut self,
        rels: Vec<String>,
        folder: Option<FolderId>,
        cx: &mut Context<Self>,
    ) {
        if self.lib.is_none() || rels.is_empty() {
            return;
        }
        let Some(root) = self.quiet.root.clone() else {
            return;
        };
        let paths: Vec<PathBuf> = self
            .quiet
            .flat
            .iter()
            .filter(|image| rels.iter().any(|rel| rel == &image.rel))
            .map(|image| image.abs_path(&root))
            .collect();
        if paths.is_empty() {
            return;
        }
        let count = paths.len();
        self.start_import_into(vec![crate::api::ImportSource::Paths(paths)], folder);
        self.show_notice(format!("正在导入所选 {count} 张图片到图库…"));
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 卡片单击：普通点击单选、Ctrl/Cmd 点击切换、Shift 点击连选；双击进详情。
    pub(crate) fn on_quiet_card_click(
        &mut self,
        ix: usize,
        ev: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if ev.button != MouseButton::Left {
            return;
        }
        let Some(image) = self.quiet.flat.get(ix).cloned() else {
            return;
        };
        if ev.click_count >= 2 {
            self.open_quiet_detail(ix, cx);
            return;
        }
        let mods = ev.modifiers;
        if mods.shift {
            let anchor = self
                .quiet
                .anchor_rel
                .as_deref()
                .and_then(|rel| self.quiet.flat.iter().position(|image| image.rel == rel))
                .unwrap_or(ix);
            let (lo, hi) = if anchor <= ix { (anchor, ix) } else { (ix, anchor) };
            self.quiet.selection = self
                .quiet
                .flat
                .get(lo..=hi)
                .map(|slice| slice.iter().map(|image| image.rel.clone()).collect())
                .unwrap_or_default();
        } else if mods.control || mods.platform {
            if let Some(pos) = self.quiet.selection.iter().position(|rel| rel == &image.rel) {
                self.quiet.selection.remove(pos);
            } else {
                self.quiet.selection.push(image.rel.clone());
                self.quiet.anchor_rel = Some(image.rel.clone());
            }
        } else {
            self.quiet.selection = vec![image.rel.clone()];
            self.quiet.anchor_rel = Some(image.rel.clone());
        }
        if !self.quiet.selection.is_empty() {
            self.set_inspector_open(true);
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 点击空白：取消选中并结束框选。
    pub(crate) fn clear_quiet_selection(&mut self, cx: &mut Context<Self>) {
        self.quiet.marquee = None;
        self.quiet.marquee_anchor = None;
        if !self.quiet.selection.is_empty() {
            self.quiet.selection.clear();
            self.quiet.anchor_rel = None;
            cx.notify();
        }
    }

    /// 框选命中测试（内容坐标，y 已含滚动偏移）。
    pub(crate) fn quiet_marquee_hits(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<String> {
        if x1 <= x0 || y1 <= y0 || self.quiet.flat.is_empty() {
            return Vec::new();
        }
        let (mode, cols, tile_w) = (
            self.quiet.layout_key.0,
            self.quiet.layout_key.1.max(1),
            self.quiet.layout_key.3 as f32 / 2.0,
        );
        let hit = |x: f32, y: f32, w: f32, h: f32| x < x1 && x + w > x0 && y < y1 && y + h > y0;
        let mut out = Vec::new();
        match mode {
            0 => {
                for card in self.quiet.masonry.iter() {
                    if hit(card.x, card.y, tile_w, card.h) {
                        if let Some(image) = self.quiet.flat.get(card.ix) {
                            out.push(image.rel.clone());
                        }
                    }
                }
            }
            1 => {
                let row_h = quiet_row_tile_h(self.navigation.tile_scale);
                let rows = build_flat_rows(self.quiet.flat.len(), cols);
                for (row_ix, row) in rows.iter().enumerate() {
                    let ry = TOP_SAFE_H + row_ix as f32 * (row_h + super::QUIET_CARD_GAP);
                    if !hit(0.0, ry, tile_w * cols as f32, row_h) {
                        continue;
                    }
                    for c in 0..cols {
                        let ix = row.start + c;
                        let Some(image) = self.quiet.flat.get(ix) else {
                            break;
                        };
                        let cx0 = c as f32 * (tile_w + super::QUIET_CARD_GAP);
                        if hit(cx0, ry, tile_w, row_h) {
                            out.push(image.rel.clone());
                        }
                    }
                }
            }
            _ => {
                let row_h = super::QUIET_LIST_ROW_H;
                let first = (((y0 - TOP_SAFE_H) / row_h).floor().max(0.0)) as usize;
                let last = (((y1 - TOP_SAFE_H) / row_h).ceil().max(0.0)) as usize;
                for ix in first..=last.min(self.quiet.flat.len().saturating_sub(1)) {
                    let ry = TOP_SAFE_H + ix as f32 * row_h;
                    if hit(0.0, ry, 10_000.0, row_h) {
                        out.push(self.quiet.flat[ix].rel.clone());
                    }
                }
            }
        }
        out
    }

    /// 框选拖拽：窗口坐标换算内容坐标，实时选中经过的卡片。
    pub(crate) fn on_quiet_drag_move(
        &mut self,
        ev: &DragMoveEvent<MarqueeDrag>,
        cx: &mut Context<Self>,
    ) {
        let Some((anchor, base)) = self.quiet.marquee_anchor.clone() else {
            return;
        };
        let bounds = ev.bounds;
        let pos = ev.event.position;
        let width = bounds.size.width.as_f32().max(1.0);
        let height = bounds.size.height.as_f32().max(1.0);
        let local = |p: Point<Pixels>| {
            (
                (p.x - bounds.origin.x).as_f32().clamp(0.0, width),
                (p.y - bounds.origin.y).as_f32().clamp(0.0, height),
            )
        };
        let (sx, sy) = local(anchor);
        let (px_, py) = local(pos);
        let scroll_top = (-self.quiet.scroll.offset().y.as_f32()).max(0.0);
        let x0 = sx.min(px_);
        let x1 = sx.max(px_);
        let y0 = sy.min(py) + scroll_top;
        let y1 = sy.max(py) + scroll_top;
        let hits = self.quiet_marquee_hits(x0, y0, x1, y1);
        let base_set: std::collections::HashSet<&str> =
            base.iter().map(String::as_str).collect();
        let hit_set: std::collections::HashSet<&str> =
            hits.iter().map(String::as_str).collect();
        let next: Vec<String> = self
            .quiet
            .flat
            .iter()
            .filter(|image| {
                base_set.contains(image.rel.as_str()) || hit_set.contains(image.rel.as_str())
            })
            .map(|image| image.rel.clone())
            .collect();
        let changed = next != self.quiet.selection;
        self.quiet.selection = next;
        self.quiet.marquee = Some(MarqueeState {
            start: anchor,
            current: pos,
            bounds,
            active: true,
        });
        if changed {
            cx.notify();
        }
    }

    /// 框选结束：清选框并同步信息栏（含空选）。
    pub(crate) fn finish_quiet_marquee(&mut self, cx: &mut Context<Self>) {
        let was_active = self.quiet.marquee.as_ref().map(|m| m.active).unwrap_or(false);
        self.quiet.marquee = None;
        self.quiet.marquee_anchor = None;
        if was_active {
            if !self.quiet.selection.is_empty() {
                self.set_inspector_open(true);
            }
            cx.notify();
        }
    }

    pub(super) fn sync_quiet_layout(&mut self) {
        let mode = match self.navigation.view_mode {
            ViewMode::Waterfall => 0u8,
            ViewMode::Rows => 1u8,
            ViewMode::List => 2u8,
        };
        let (_, cols, tile_w) =
            quiet_layout_metrics(self.collection.content_w, mode, self.navigation.tile_scale);
        let key = (mode, cols, self.quiet.epoch, (tile_w * 2.0) as u32);
        if self.quiet.layout_key == key {
            return;
        }
        self.quiet.layout_key = key;
        let total = self.quiet.flat.len();
        let mut rows: Vec<QuietFlatRow> = Vec::new();
        let mut sizes: Vec<Size<Pixels>> = Vec::new();
        match mode {
            0 => {
                let masonry = build_quiet_masonry(&self.quiet.flat, cols, tile_w, TOP_SAFE_H);
                let band_count = masonry.bands.len().max(1);
                for i in 0..band_count {
                    rows.push(QuietFlatRow { start: i });
                    let h = if i + 1 == band_count {
                        (masonry.total_h - i as f32 * MASONRY_BAND).max(1.0)
                    } else {
                        MASONRY_BAND
                    };
                    sizes.push(size(px(self.collection.content_w), px(h)));
                }
                self.quiet.masonry = Rc::new(masonry.cards);
                self.quiet.bands = Rc::new(masonry.bands);
            }
            _ => {
                let plan = build_quiet_rows(total, mode, cols, self.navigation.tile_scale);
                let mut next = 0usize;
                for (h, count) in plan {
                    if count == usize::MAX {
                        rows.push(QuietFlatRow { start: usize::MAX });
                    } else {
                        rows.push(QuietFlatRow { start: next });
                        next += count;
                    }
                    sizes.push(size(px(self.collection.content_w), px(h)));
                }
                self.quiet.masonry = Rc::new(Vec::new());
                self.quiet.bands = Rc::new(Vec::new());
            }
        }
        let _ = BOTTOM_SAFE_H;
        self.quiet.rows = Rc::new(rows);
        self.quiet.sizes = Rc::new(sizes);
    }
}
