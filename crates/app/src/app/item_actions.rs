//! Main-window coordination.

use crate::*;

impl AppView {
    // ---------- 通用动作（供快捷键 / 右键菜单 / 检查器 / 预览复用） ----------

    /// 从回收站恢复：成功提示由后台逐项结果驱动，绝不先于磁盘成功弹出。
    pub(crate) fn restore_items(&mut self, ids: Vec<ItemId>, cx: &mut Context<Self>) {
        if self.modal.has_pending_restore() || ids.is_empty() || crate::state::external_search::selection_has_external_ids(&ids) {
            return;
        }
        let library_stamp = self
            .lib
            .as_ref()
            .map(crate::bg::library_stamp)
            .unwrap_or_default();
        let request_id = crate::bg::next_recapture_request_id();
        self.modal.begin_trash_op(crate::state::modal::PendingTrashOp {
            library_stamp,
            request_id,
            ids: ids.clone(),
            kind: crate::state::modal::TrashOpKind::Restore,
        });
        self.bg.send(Job::RestoreTracked { ids, request_id });
        cx.notify();
    }

    pub fn trash_items(&mut self, ids: Vec<ItemId>, cx: &mut Context<Self>) {
        if ids.is_empty() || crate::state::external_search::selection_has_external_ids(&ids) {
            return;
        }
        // 被删除的条目若正挂着「装好引擎自动续下」，意图随之作废：
        // 否则稍后引擎安装成功会把回收站里的视频重新拉起来。
        self.video.clear_pending_if_in(&ids);
        let library_stamp = self
            .lib
            .as_ref()
            .map(crate::bg::library_stamp)
            .unwrap_or_default();
        let request_id = crate::bg::next_recapture_request_id();
        self.modal.begin_trash_op(crate::state::modal::PendingTrashOp {
            library_stamp,
            request_id,
            ids: ids.clone(),
            kind: crate::state::modal::TrashOpKind::Trash,
        });
        self.bg.send(Job::TrashTracked { ids, request_id });
        cx.notify();
    }

    /// 删除入口的统一闸门：批量 ≥5 项或含带文字批注的高亮时先确认，其余直接进回收站。
    pub fn request_trash(&mut self, ids: Vec<ItemId>, cx: &mut Context<Self>) {
        if ids.is_empty() || crate::state::external_search::selection_has_external_ids(&ids) {
            return;
        }
        if ids.len() >= BATCH_DELETE_CONFIRM_MIN || self.selection_has_noted_highlights(&ids) {
            self.open_confirm_trash_dialog(ids, cx);
            return;
        }
        self.trash_items(ids, cx);
    }

    /// 选中集合里是否有「带文字批注的高亮」（删前值得确认一笔）。
    pub(crate) fn selection_has_noted_highlights(&self, ids: &[ItemId]) -> bool {
        let mut check = |item: &Item| {
            ids.contains(&item.id)
                && item
                    .highlights
                    .iter()
                    .any(|hl| !hl.note.trim().is_empty())
        };
        if let Some((_, item, _)) = &self.collection.sel_item {
            if check(item) {
                return true;
            }
        }
        if self.collection.sel_items.iter().any(check) {
            return true;
        }
        if let Some(item) = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.item.as_ref())
        {
            if check(item) {
                return true;
            }
        }
        false
    }

    /// 压入多步撤销栈（超过上限丢最旧的）。
    pub(crate) fn push_undo_action(&mut self, action: UndoAction) {
        self.undo_stack.push(action);
        if self.undo_stack.len() > UNDO_STACK_MAX {
            let overflow = self.undo_stack.len() - UNDO_STACK_MAX;
            self.undo_stack.drain(0..overflow);
        }
    }

    #[allow(dead_code)]
    pub fn undo_last_trash(&mut self, cx: &mut Context<Self>) {
        self.undo_from_toast(cx);
    }

    /// 批量改状态（收件箱整理 / 归档 / 取消归档）。
    /// 先发补丁再发查询：后台线程 FIFO，查询一定看到新状态。
    /// 记录这些条目改动前的状态，供 Toast「撤销」逐组回滚。
    pub(crate) fn previous_statuses(&self, ids: &[ItemId]) -> Option<Vec<(ItemId, ItemStatus)>> {
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let prev = self
                .collection.sel_item
                .as_ref()
                .filter(|(cur, _, _)| cur == id)
                .map(|(_, item, _)| item.status)
                .or_else(|| {
                    self.collection.sel_items
                        .iter()
                        .find(|item| &item.id == id)
                        .map(|item| item.status)
                })
                .or_else(|| {
                    self.clip_reader
                        .as_ref()
                        .and_then(|clip| clip.item.as_ref())
                        .filter(|item| &item.id == id)
                        .map(|item| item.status)
                })?;
            out.push((id.clone(), prev));
        }
        Some(out)
    }

    pub fn set_status_for(
        &mut self,
        ids: Vec<ItemId>,
        status: ItemStatus,
        toast: String,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() || crate::state::external_search::selection_has_external_ids(&ids) {
            return;
        }
        let leaves_view = match &self.navigation.nav {
            NavSel::Archived => status != ItemStatus::Archived,
            NavSel::Trash => false,
            NavSel::Inbox => status != ItemStatus::Inbox,
            // 「全部 / 未读 / 文件夹 / 标签」等视图都排除已归档条目。
            _ => status == ItemStatus::Archived,
        };
        if leaves_view {
            let exiting: Vec<String> = ids
                .iter()
                .filter(|id| self.collection.items.iter().any(|i| &i.id == *id))
                .cloned()
                .collect();
            self.presentation.card_exit.begin(exiting, Instant::now());
        }
        let prev = self.previous_statuses(&ids);
        let patch = Patch {
            status: Some(status),
            ..Default::default()
        };
        if ids.len() == 1 {
            self.bg.send(Job::Patch {
                id: ids[0].clone(),
                patch,
            });
        } else {
            self.bg.send(Job::PatchMany { ids, patch });
        }
        self.collection.selection.clear();
        self.load_selection();
        self.defer_query_after_exit();
        match prev {
            Some(entries) if entries.iter().any(|(_, s)| *s != status) => {
                self.push_undo_action(UndoAction::Status { entries });
                self.show_undo_notice(toast);
            }
            _ => {
                self.show_notice(toast);
            }
        }
        cx.notify();
    }

    pub fn set_read_for(
        &mut self,
        ids: Vec<ItemId>,
        read: bool,
        show_toast: bool,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        crate::state::collection::mark_items_read(&mut self.collection.items, &ids, read);
        if let Some((cur_id, cur_item, _)) = &mut self.collection.sel_item {
            if ids.contains(cur_id) {
                cur_item.read = read;
            }
        }
        if let Some(clip) = &mut self.clip_reader {
            if let Some(it) = &mut clip.item {
                if ids.contains(&it.id) {
                    it.read = read;
                }
            }
        }
        let patch = Patch {
            read: Some(read),
            ..Default::default()
        };
        if ids.len() == 1 {
            self.bg.send(Job::Patch {
                id: ids[0].clone(),
                patch,
            });
        } else {
            self.bg.send(Job::PatchMany { ids, patch });
        }
        if show_toast {
            self.show_notice(if read {
                crate::i18n::t("已标为已读").into()
            } else {
                crate::i18n::t("已标为未读").into()
            });
        }
        cx.notify();
    }

    pub fn add_tag_to_items(&mut self, ids: Vec<ItemId>, tag: String, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        let count = ids.len();
        let patch = Patch {
            add_tags: vec![tag.clone()],
            ..Default::default()
        };
        if ids.len() == 1 {
            self.bg.send(Job::Patch {
                id: ids[0].clone(),
                patch,
            });
        } else {
            self.bg.send(Job::PatchMany { ids, patch });
        }
        self.show_notice(crate::i18n::tf("已为 {count} 项添加标签 #{tag}", &[("count", format!("{}", count)), ("tag", format!("{}", tag))]));
        cx.notify();
    }

    pub fn export_items(&mut self, ids: Vec<ItemId>, cx: &mut Context<Self>) {
        if ids.is_empty() || crate::state::external_search::selection_has_external_ids(&ids) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let Some(dest_dir) = crate::pick::folder(crate::i18n::t("选择导出目标文件夹")).await else {
                #[cfg(target_family = "wasm")]
                let _ = this.update(cx, |this, cx| {
                    this.show_notice(crate::i18n::t("网页演示版不支持导出原图").to_string());
                    cx.notify();
                });
                #[cfg(not(target_family = "wasm"))]
                let _ = &this;
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.bg.send(Job::Export { ids, dest_dir });
                cx.notify();
            });
        })
        .detach();
    }

    /// 外部仓库列表 → 设置持久化（名称/路径/类型 + 最近一次图片数缓存）。
    pub(crate) fn persist_quiet_repos(&mut self) {
        self.settings.quiet_repos =
            state::quiet::repos_to_settings(&self.quiet.repos, &self.quiet.repo_counts);
        self.save_preferences();
    }

    pub(crate) fn set_tile_scale_value(&mut self, value: f32, cx: &mut Context<Self>) {
        let next = value.clamp(140.0, 360.0);
        let delta = next - self.navigation.tile_scale;
        if delta.abs() > 0.5 {
            self.adjust_tile_scale(delta);
            if self.quiet_gallery_active() {
                self.quiet.epoch += 1;
            }
            cx.notify();
        }
    }

    pub fn adjust_tile_scale(&mut self, delta: f32) {
        let next = if delta == 0.0 {
            215.0
        } else {
            (self.navigation.tile_scale + delta).clamp(140.0, 360.0)
        };
        if (next - self.navigation.tile_scale).abs() > 0.5 {
            self.navigation.tile_scale = next;
            self.collection.layout_sig = (255, 0, 0, 0, false);
            if self.quiet_gallery_active() {
                // Quiet 的瀑布流行高按密度即时重排，必须推进世代才会重算排版。
                self.quiet.epoch += 1;
            }
            #[cfg(feature = "devtools")]
            {
                self.dev_dirty = true;
            }
            self.save_preferences();
        }
    }

    pub fn original_for_preview(&mut self, id: &str) -> Option<PathBuf> {
        let cached = self.library.orig_cache.get(id).cloned();
        if let Some(path) = cached {
            return Some(path);
        }
        // 示范库没有真实本地原图：直接交给 Placeholder 色卡，不排后台任务。
        if self.fake_backend {
            return None;
        }
        // 失败条目绝不重发：否则 QuickLook/Detail 每帧都会打一次后台任务。
        if original_needs_request(
            false,
            self.library.orig_pending.contains(id),
            self.library.orig_failed.contains_key(id),
        ) {
            self.library.orig_pending.insert(id.to_string());
            self.bg.send(Job::OriginalForPreview(id.to_string()));
        }
        None
    }

    // ---------- 数据请求 ----------

    pub(crate) fn build_filter(&self) -> Filter {
        let mut filter = Filter {
            text: self.navigation.search_text.clone(),
            colors: self.navigation.conds.colors.clone(),
            exts: self.navigation.conds.exts.clone(),
            tags: self.navigation.conds.tags.clone(),
            folders: self.navigation.conds.folders.clone(),
            // 类型芯片：只选一种才生效；两种都选等于不限（当前空间类型一一对应时无入口）。
            kind: if self.navigation.conds.kinds.len() == 1 {
                self.navigation.conds.kinds.first().copied()
            } else {
                None
            },
            scope: Some(self.space.scope()),
            ..Default::default()
        };
        // 整理状态是普通条件，不再依赖「全部」导航；芯片可见即可清除。
        filter.orientation = self.navigation.conds.orientation;
        filter.uncategorized = self.navigation.conds.uncategorized;
        filter.untagged = self.navigation.conds.untagged;
        filter.rating = self.navigation.conds.rating;
        match &self.navigation.nav {
            NavSel::All => {}
            NavSel::Unread => filter.unread = true,
            NavSel::Inbox => filter.inbox = true,
            NavSel::Archived => filter.archived = true,
            NavSel::Highlighted => filter.has_highlights = true,
            // 旧导航残留（信息栏跳转等）：作为附加条件并入同一张 Filter。
            NavSel::Uncategorized => filter.uncategorized = true,
            NavSel::Untagged => filter.untagged = true,
            NavSel::Tag(t) => {
                if !filter.tags.contains(t) {
                    filter.tags.push(t.clone());
                }
            }
            NavSel::Folder(f) => {
                if !filter.folders.contains(f) {
                    filter.folders.push(f.clone());
                }
            }
            NavSel::Trash => filter.trashed = true,
            // Quiet 仓库是独立只读视图（不来自图库条目），查询按「全部」兜底。
            NavSel::QuietRepo(_) => {}
        }
        filter
    }

    pub fn request_query(&mut self, clear_selection: bool) {
        self.query_gen += 1;
        self.query_clear_on_apply = clear_selection;
        self.presentation.deferred_query = None;
        self.presentation.load_error = None;
        // 显式查询以当前文本为准：取消防抖并记录已应用词，避免重复一发。
        self.navigation.search_debounce_at = None;
        self.navigation.last_query_text = self.navigation.search_text.clone();
        self.presentation.loading.start(Instant::now());
        let filter = self.build_filter();
        self.collection.query_key =
            crate::state::collection::query_key_for(&filter, self.navigation.sort);
        self.collection.note_query_requested(self.query_gen);
        self.bg.send(Job::Query {
            generation: self.query_gen,
            filter,
            sort: self.navigation.sort,
        });
        self.request_external_search();
    }

    /// 数据已立即提交，但把本地列表刷新推迟到离场动画之后；
    /// - 统一 `clear_selection = false`：只按新列表 retain 仍有效的选中项，绝不误清用户新选区；
    /// - 已有挂起刷新时保留更早的到期时间，连续快删不会无限推迟第一张卡的收拢；
    /// - 挂上视图代际，切视图后到期的刷新直接丢弃。
    pub(crate) fn defer_query_after_exit(&mut self) {
        if self.presentation.card_exit.active_count() == 0 {
            self.request_query(false);
            return;
        }
        let hold = ui::card_exit::EXIT_SHRINK_MS as u64 + 24;
        let due = Instant::now() + Duration::from_millis(hold);
        match self.presentation.deferred_query {
            Some((existing, _, generation)) if generation == self.presentation.view_gen && existing <= due => {}
            _ => self.presentation.deferred_query = Some((due, false, self.presentation.view_gen)),
        }
    }

    /// 切空间 / 导航 / 筛选 / 搜索历史时统一断开上一视图的离场与延迟刷新。
    pub(crate) fn break_view_motion(&mut self) {
        self.presentation.view_gen = self.presentation.view_gen.wrapping_add(1);
        self.presentation.card_exit.clear();
        self.presentation.deferred_query = None;
    }

    pub fn load_selection(&mut self) {
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        self.interaction.exif_open = false;
        self.interaction.meta_more_open = false;
        // 快看内切图先保留旧内容到新数据回包再替换（信息栏被浮层遮挡，没有误操作
        // 旧内容的机会）；图库点击/多选/切库等其余路径照旧先清空，显示「加载中…」。
        if !selection_keeps_stale_content(self.modal.overlay.as_ref().map(|ov| ov.mode)) {
            self.collection.sel_item = None;
        }
        self.collection.sel_items.clear();
        // 外部只读搜索结果不走内部后端 Item/Items 查询，由只读信息栏直接展示。
        if crate::state::external_search::selected_external_item(
            &self.collection.items,
            &self.collection.selection,
        )
        .is_some()
        {
            return;
        }
        match self.collection.selection.len() {
            0 => {}
            1 => {
                self.bg.send(Job::Item {
                    id: self.collection.selection[0].clone(),
                    want_exif: true,
                });
            }
            _ => {
                self.bg.send(Job::Items(self.collection.selection.clone()));
            }
        }
    }

    pub fn select_index(&mut self, ix: usize, extend: bool, cx: &mut Context<Self>) {
        if self.collection.items.is_empty() {
            return;
        }
        // 方向键/列表交互属于列表内选择：取消尚未落地的外部跳转 reveal，不产生新请求。
        self.cancel_clip_reveal();
        // 外部搜索结果只读：允许单选对齐主图库选中/信息栏，但绝不与内部多选混合。
        if self
            .collection
            .items
            .get(ix.min(self.collection.items.len() - 1))
            .is_some_and(|item| item.origin.is_some())
        {
            if extend {
                return;
            }
            self.flush_editing(cx);
            let ix = ix.min(self.collection.items.len() - 1);
            let id = self.collection.items[ix].id.clone();
            self.collection.selection = vec![id];
            self.collection.anchor_ix = Some(ix);
            self.load_selection();
            self.scroll_index_into_view(ix);
            cx.notify();
            return;
        }
        // 切卡片前先把未提交的标题 / 备注写回它开始编辑时的条目，绝不丢字。
        self.flush_editing(cx);
        let ix = ix.min(self.collection.items.len() - 1);
        if self.selection_has_external() {
            self.collection.selection.clear();
            self.collection.anchor_ix = None;
        }
        if extend {
            let anchor = self.collection.anchor_ix.unwrap_or(ix);
            let (lo, hi) = if anchor <= ix {
                (anchor, ix)
            } else {
                (ix, anchor)
            };
            self.collection.selection = self.collection.items[lo..=hi].iter().filter(|i| i.origin.is_none()).map(|i| i.id.clone()).collect();
            self.load_selection();
        } else {
            let already = selection_already_loaded(
                &self.collection.selection,
                self.collection.sel_item.as_ref().map(|(id, _, _)| id.as_str()),
                &self.collection.items[ix].id,
            );
            self.collection.selection = vec![self.collection.items[ix].id.clone()];
            self.collection.anchor_ix = Some(ix);
            // 同一项重复选中（快看开关/切图）不重载检查器数据，避免预览区熄灭再重建。
            if !already {
                self.load_selection();
            }
        }
        if self.space == AppSpace::Clips && self.collection.selection.len() == 1 {
            self.open_clip_in_pane(self.collection.selection[0].clone(), cx);
        }
        self.scroll_index_into_view(ix);
        cx.notify();
    }

    pub(crate) fn scroll_index_into_view(&self, ix: usize) {
        if self.space == AppSpace::Clips {
            self.collection.list_handle
                .scroll_to_item(ix + 1, ScrollStrategy::Nearest);
            return;
        }
        match self.navigation.view_mode {
            ViewMode::List => {
                self.collection.list_handle
                    .scroll_to_item(ix + 1, ScrollStrategy::Nearest);
            }
            ViewMode::Rows => {
                let row = ix / self.collection.cols.max(1);
                self.collection.list_handle
                    .scroll_to_item(row + 1, ScrollStrategy::Nearest);
            }
            ViewMode::Waterfall => {
                if let Some(card) = self.collection.mason.get(ix) {
                    let viewport = self.collection.list_handle.bounds().size.height.as_f32().max(200.0);
                    let cur_y = -self.collection.list_handle.offset().y.as_f32();
                    let top_safe = TOP_SAFE_H + self.top_banner_extra();
                    if card.y < cur_y + top_safe {
                        let target = (card.y - top_safe - 12.0).max(0.0);
                        self.collection.list_handle.set_offset(point(px(0.), px(-target)));
                    } else if card.y + card.h > cur_y + viewport - 24.0 {
                        let target = (card.y + card.h - viewport + 36.0).max(0.0);
                        self.collection.list_handle.set_offset(point(px(0.), px(-target)));
                    }
                }
            }
        }
    }

    pub(crate) fn navigate_arrow(&mut self, dir: &str, shift: bool, cx: &mut Context<Self>) {
        // Quiet 图库是只读浏览视图：方向键不参与图库选中与列表导航。
        if self.quiet_gallery_active() {
            return;
        }
        if self.collection.items.is_empty() {
            return;
        }
        let cur = self
            .collection.selection
            .last()
            .and_then(|id| self.collection.items.iter().position(|i| &i.id == id));
        let Some(cur_ix) = cur else {
            self.select_index(0, false, cx);
            return;
        };

        let mut next_ix = if self.space == AppSpace::Clips {
            match dir {
                "up" | "left" => cur_ix.saturating_sub(1),
                "down" | "right" => (cur_ix + 1).min(self.collection.items.len() - 1),
                _ => cur_ix,
            }
        } else {
            match self.navigation.view_mode {
            ViewMode::List => match dir {
                "up" | "left" => cur_ix.saturating_sub(1),
                "down" | "right" => (cur_ix + 1).min(self.collection.items.len() - 1),
                _ => cur_ix,
            },
            ViewMode::Rows => {
                let cols = self.collection.cols.max(1);
                match dir {
                    "left" => cur_ix.saturating_sub(1),
                    "right" => (cur_ix + 1).min(self.collection.items.len() - 1),
                    "up" => cur_ix.saturating_sub(cols),
                    "down" => (cur_ix + cols).min(self.collection.items.len() - 1),
                    _ => cur_ix,
                }
            }
            ViewMode::Waterfall => {
                let Some(cur_card) = self.collection.mason.get(cur_ix).copied() else {
                    return;
                };
                let cx0 = cur_card.x + self.collection.tile_w * 0.5;
                let cy0 = cur_card.y + cur_card.h * 0.5;
                let mut best: Option<(usize, f32)> = None;
                for c in self.collection.mason.iter() {
                    if c.ix == cur_ix {
                        continue;
                    }
                    let cx1 = c.x + self.collection.tile_w * 0.5;
                    let cy1 = c.y + c.h * 0.5;
                    let dx = cx1 - cx0;
                    let dy = cy1 - cy0;
                    let (ok, score) = match dir {
                        "left" => (dx < -10.0, dx.abs() + dy.abs() * 2.2),
                        "right" => (dx > 10.0, dx.abs() + dy.abs() * 2.2),
                        "up" => (dy < -10.0 && dx.abs() < self.collection.tile_w * 0.6, dy.abs() + dx.abs() * 4.0),
                        "down" => (dy > 10.0 && dx.abs() < self.collection.tile_w * 0.6, dy.abs() + dx.abs() * 4.0),
                        _ => (false, f32::MAX),
                    };
                    if ok && best.map(|(_, s)| score < s).unwrap_or(true) {
                        best = Some((c.ix, score));
                    }
                }
                best.map(|(ix, _)| ix).unwrap_or(cur_ix)
            }
        }
        };
        // 混合列表里方向键跳过外部只读结果，避免选区落到外部条目后误走内部操作。
        if self
            .collection
            .items
            .get(next_ix)
            .is_some_and(|item| item.origin.is_some())
        {
            let step = match dir {
                "up" | "left" => -1isize,
                _ => 1isize,
            };
            let mut probe = next_ix as isize + step;
            while probe >= 0 && (probe as usize) < self.collection.items.len() {
                let candidate = probe as usize;
                if self.collection.items[candidate].origin.is_none() {
                    next_ix = candidate;
                    break;
                }
                probe += step;
            }
            if self
                .collection
                .items
                .get(next_ix)
                .is_some_and(|item| item.origin.is_some())
            {
                return;
            }
        }
        self.select_index(next_ix, shift, cx);
    }

    pub fn on_tile_mouse_down(
        &mut self,
        ix: usize,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_clip_reveal();
        self.navigation.context_menu = None;
        if self.navigation.search_open {
            // 点击图片直接失焦关闭输入条，保留当前搜索词与结果！
            self.dismiss_search_bar(window, cx);
        }
        if ev.button != MouseButton::Left {
            return;
        }
        self.grid_focus.focus(window, cx);
        let mods = ev.modifiers;
        // 外部搜索结果只读：双击跳到所属外部仓库查看，单击与主图库一样选中并显示只读信息。
        if let Some(origin) = self
            .collection
            .items
            .get(ix)
            .and_then(|item| item.origin.clone())
        {
            if ev.click_count >= 2 {
                self.open_external_result(&origin, window, cx);
                cx.notify();
                return;
            }
            self.flush_editing(cx);
            let id = self.collection.items[ix].id.clone();
            self.collection.selection = vec![id];
            self.collection.anchor_ix = Some(ix);
            self.load_selection();
            self.scroll_index_into_view(ix);
            cx.notify();
            return;
        }

        if ev.click_count >= 2 {
            if self.space == AppSpace::Clips {
                if let Some(item) = self.collection.items.get(ix) {
                    if item.kind == ItemKind::Image {
                        self.open_preview_with_window(ix, window, cx);
                    } else {
                        self.clip_focus_mode = !self.clip_focus_mode;
                        self.collection.layout_sig = (255, 0, 0, 0, false);
                    }
                }
            } else {
                self.open_detail(ix, cx);
            }
            cx.notify();
            return;
        }

        let Some(item) = self.collection.items.get(ix) else {
            return;
        };
        if self.selection_has_external() {
            self.collection.selection.clear();
            self.collection.anchor_ix = None;
        }
        let id = item.id.clone();
        if item.kind == ItemKind::Image {
            self.prepare_drag_original(&id);
        }
        if mods.control || mods.platform {
            if let Some(pos) = self.collection.selection.iter().position(|x| x == &id) {
                self.collection.selection.remove(pos);
            } else {
                self.collection.selection.push(id.clone());
                self.collection.anchor_ix = Some(ix);
            }
        } else if mods.shift {
            let anchor = self.collection.anchor_ix.unwrap_or(ix);
            let (lo, hi) = if anchor <= ix {
                (anchor, ix)
            } else {
                (ix, anchor)
            };
            self.collection.selection = self.collection.items[lo..=hi].iter().filter(|i| i.origin.is_none()).map(|i| i.id.clone()).collect();
        } else {
            self.collection.selection = vec![id.clone()];
            self.collection.anchor_ix = Some(ix);
        }
        // 不再强行弹开已手动关闭的检查器，避免瀑布流抖动
        self.load_selection();
        if self.space == AppSpace::Clips && self.collection.selection.len() == 1 {
            self.open_clip_in_pane(id, cx);
        }
        cx.notify();
    }

    pub fn on_tile_right_click(
        &mut self,
        ix: usize,
        pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_clip_reveal();
        self.grid_focus.focus(window, cx);
        let Some(item) = self.collection.items.get(ix) else {
            return;
        };
        // 外部搜索结果不在主图库提供内部右键操作，避免误走删除/改写。
        if item.origin.is_some() {
            return;
        }
        let id = item.id.clone();
        if !self.collection.selection.iter().any(|s| s == &id) {
            self.collection.selection = vec![id.clone()];
            self.collection.anchor_ix = Some(ix);
            self.load_selection();
        }
        self.show_context_menu(ContextMenu {
            kind: ContextMenuKind::Item(id),
            pos,
        });
        cx.notify();
    }


}
