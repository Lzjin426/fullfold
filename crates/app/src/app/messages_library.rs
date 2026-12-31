//! Main-window background message handling.

use crate::*;

impl AppView {
    pub(crate) fn handle_library_message(
        &mut self,
        msg: Msg,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match msg {
            msg @ Msg::ExternalSearchResults { .. } => {
                self.handle_external_search_message(msg, cx);
            }
            msg @ Msg::ExternalTagCounts { .. } => {
                self.handle_external_tag_counts_message(msg, cx);
            }
            msg @ Msg::PanelExternalSearchResults { .. } => {
                self.handle_panel_external_search_message(msg, cx);
            }
            Msg::ExternalThumb { id, px, generation, path } => {
                self.handle_external_thumb_message(id, px, generation, path, cx);
            }
            Msg::Opened(Ok(info)) => {
                println!(
                    "OPENED {} in {}ms proc={}ms",
                    info.root.display(),
                    self.boot.elapsed().as_millis(),
                    boot_perf::ms()
                );
                self.attach_library(info, window, cx);
            }
            #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
            Msg::DevSamples(result) => {
                match result {
                    Ok(outcome) => {
                        self.dev_samples_state = match outcome.status {
                            fullfold_core::dev_samples::DevSeedStatus::Seeded => "seeded",
                            fullfold_core::dev_samples::DevSeedStatus::UpToDate => "up-to-date",
                            fullfold_core::dev_samples::DevSeedStatus::SkippedNonEmpty => "skipped",
                        };
                        if outcome.status == fullfold_core::dev_samples::DevSeedStatus::Seeded {
                            let mut body = crate::i18n::tf(
                                "已为开发库生成 {} 条样例（统一标签 dev-samples）。",
                                &[("0", format!("{}", outcome.seeded))],
                            );
                            if outcome.video
                                == fullfold_core::dev_samples::DevVideoStatus::SkippedNoFfmpeg
                            {
                                body.push_str(crate::i18n::t(
                                    "视频样例因本机未安装 ffmpeg 已跳过。",
                                ));
                            }
                            if let Some(skipped) = outcome.skipped.first() {
                                body.push_str(skipped);
                                body.push('。');
                            }
                            body.push_str(crate::i18n::t(
                                "用 fullfold-cli dev-samples --reset 可随时重置。",
                            ));
                            self.notify_important(
                                "dev-samples",
                                crate::i18n::t("开发版测试样例已就绪"),
                                body,
                                false,
                                None,
                            );
                            self.refresh_stats();
                            self.request_query(false);
                        }
                    }
                    Err(error) => {
                        self.dev_samples_state = "failed";
                        eprintln!("DEV-SAMPLES seed failed: {error}");
                    }
                }
                // 样例状态变化要立刻落到 devtools 状态文件（E2E 等待 seed 完成）。
                #[cfg(feature = "devtools")]
                crate::devtools::touch_state(self, cx);
                cx.notify();
            }
            Msg::RatingSaved {
                library_gen,
                request_id,
                result,
            } => self.apply_rating_saved(library_gen, request_id, result, cx),
            Msg::RatingsRefreshed {
                library_gen,
                request_id,
                result,
            } => self.apply_ratings_refreshed(library_gen, request_id, result, cx),
            Msg::Opened(Err(e)) => {
                crate::app::media_notes_switch::library_switch_open_failed(&mut self.media_notes);
                let humanized = crate::error_copy::humanize(&e);
                if self.cloud_sync.pending_merge_ready.is_some() {
                    // 合并图库切换失败：丢弃暂存合并库、退出 MergePreparing 并保留原库与云端；
                    // 原图库会话/profile 不变，留在原库的云同步 LocalChoice 可重试。
                    self.cloud_sync_merge_prepare_failed(Some(humanized), cx);
                } else {
                    if self.welcome.is_none() {
                        self.open_welcome(self.lib.is_some());
                    }
                    if let Some(w) = &mut self.welcome {
                        w.busy = false;
                        w.error = Some(humanized);
                    }
                }
                // 切库失败释放门禁后，若此前有退出等待被暂缓，立即按最新状态重新评估。
                self.advance_exit_gate(false, window, cx);
            }
            Msg::Query { generation, page } => {
                if generation == self.query_gen {
                    match page {
                        Ok(page) => {
                            self.presentation.loading.finish(Instant::now());
                            self.presentation.load_error = None;
                            if boot_perf::enabled() {
                                println!(
                                    "LIST total={} space={} proc={}ms",
                                    self.collection.total,
                                    self.space.as_str(),
                                    boot_perf::ms()
                                );
                            }
                            let prev_preview = self.modal.overlay.as_ref().and_then(|ov| {
                                super::preview_keyboard::preview_list_refresh_applies(ov.source)
                                    .then(|| (ov.index, ov.item_id.clone(), ov.mode))
                            });
                            let old_previewable: Vec<bool> = self
                                .collection
                                .items
                                .iter()
                                .map(|i| matches!(i.kind, ItemKind::Image | ItemKind::Video))
                                .collect();
                            // 列表换血后悬停/长按目标都可能失效，先清掉避免误开旧下标。
                            // 同内容的新列表沿用旧 base Rc；随后 diff 合并也不重建相同条目。
                            let next_base = Rc::new(page.items);
                            if *self.collection.base_items != *next_base {
                                self.collection.base_items = next_base;
                            }
                            self.collection.base_total = page.total;
                            let list_change = self.merge_collection_items();
                            self.collection.applied_query_key =
                                self.collection.query_key.clone();
                            self.collection.note_query_applied(generation);
                            self.collection.remember_space_list(self.space);
                            self.collection.hovered_gallery_item = None;
                            self.collection.space_hold_opened_at = None;
                            // 新列表已到达：仍在列表里的离场条目继续隐藏等待下次刷新，
                            // 已被移除的条目立即释放，避免淡出结束后满透明度复活。
                            let present: HashSet<&str> = self
                                .collection
                                .items
                                .iter()
                                .map(|i| i.id.as_str())
                                .collect();
                            self.presentation
                                .card_exit
                                .retain_present(present, Instant::now());
                            self.presentation.roll_total.set(self.collection.total);
                            if self.query_clear_on_apply {
                                self.collection.selection.clear();
                                self.collection.anchor_ix = None;
                                self.collection.sel_item = None;
                                self.collection.sel_items.clear();
                                self.interaction.tag_picker_open = false;
                                self.interaction.folder_picker_open = false;
                            } else {
                                // 保留仍然存在于当前视图中的选中项
                                let valid: HashSet<&str> = self
                                    .collection
                                    .items
                                    .iter()
                                    .map(|i| i.id.as_str())
                                    .collect();
                                self.collection
                                    .selection
                                    .retain(|id| valid.contains(id.as_str()));
                                if self.collection.selection.is_empty() {
                                    self.collection.sel_item = None;
                                    self.collection.sel_items.clear();
                                }
                            }
                            // 同 id 同布局的刷新不重建行；只有列表结构变化或滚动恢复仍未消费才重置布局。
                            // 偏移已就位（如空间快照命中首帧已恢复）时，即使 Query 回包为
                            // Unchanged 也绝不二次重建整表。
                            if self
                                .collection
                                .query_needs_layout_reset(generation, list_change)
                            {
                                self.collection.layout_sig = (255, 0, 0, 0, false);
                            }
                            // 从图库出处/剪藏配图跳回原文：列表落地后选中目标文章，保留阅读器定位。
                            if let Some(pending_id) = self.clip_images.pending_reader_id.clone() {
                                if let Some(ix) = self
                                    .collection
                                    .items
                                    .iter()
                                    .position(|i| i.id == pending_id)
                                {
                                    self.collection.selection = vec![pending_id];
                                    self.collection.anchor_ix = Some(ix);
                                    self.load_selection();
                                    self.clip_images.pending_reader_id = None;
                                    self.clip_images.pending_open = None;
                                } else if self.clip_images.pending_open.take().is_some()
                                    && self.navigation.nav != NavSel::Archived
                                {
                                    // 目标文章可能已归档：自动切到归档再查一次，仍找不到才放弃标记。
                                    // 重新挂起 reveal，等归档查询落地后再滚动，避免第一次查询 Drop 后不定位。
                                    if let Some(id) = self.clip_images.pending_reader_id.clone() {
                                        self.request_clip_reveal(&id);
                                    }
                                    self.navigation.nav = NavSel::Archived;
                                    self.collection.reset_scroll_pending = true;
                                    self.request_query(false);
                                } else {
                                    self.clip_images.pending_reader_id = None;
                                    self.clip_images.pending_open = None;
                                }
                            }
                            // 剪藏三栏模式下：若当前右栏无内容（或当前项已不在列表），自动打开首条剪藏
                            if self.space == AppSpace::Clips {
                                let cur_valid = self
                                    .clip_reader
                                    .as_ref()
                                    .map(|c| self.collection.items.iter().any(|i| i.id == c.id))
                                    .unwrap_or(false);
                                if !cur_valid && self.clip_images.pending_reader_id.is_none() {
                                    if let Some(first) = self.collection.items.first().cloned() {
                                        self.collection.selection = vec![first.id.clone()];
                                        self.collection.anchor_ix = Some(0);
                                        self.load_selection();
                                        self.open_clip_in_pane(first.id, cx);
                                    } else {
                                        self.stash_active_annotation_draft(cx);
                                        self.queue_reader_image_releases();
                                        self.clip_reader = None;
                                        crate::app::translation_helpers::clear_reader_translation(
                                            &mut self.translation.reader,
                                        );
                                    }
                                } else if self.collection.selection.is_empty() {
                                    // 阅读栏文章仍有效、选中却被刷掉了（Esc/清选区刷新）：
                                    // 把选中补回该文章，避免右侧检查器空态。
                                    self.sync_clip_selection_with_reader();
                                }
                            }
                            // 列表刷新后按 ID 对齐预览：换位置更新下标，被移除则顺延；
                            // 找不到可预览项时立即关闭，避免 overlay 悬空吞按键。
                            if let Some((old_index, old_id, mode)) = prev_preview {
                                let new_ids: Vec<ItemId> = self
                                    .collection
                                    .items
                                    .iter()
                                    .map(|item| item.id.clone())
                                    .collect();
                                let new_previewable: Vec<bool> = self
                                    .collection
                                    .items
                                    .iter()
                                    .map(|i| matches!(i.kind, ItemKind::Image | ItemKind::Video))
                                    .collect();
                                match preview_index_after_refresh(
                                    old_index,
                                    old_id.as_deref(),
                                    &old_previewable,
                                    &new_ids,
                                    &new_previewable,
                                ) {
                                    Some(ix) => {
                                        let id = self.collection.items[ix].id.clone();
                                        let same = old_id.as_deref() == Some(id.as_str());
                                        if same {
                                            if let Some(ov) = &mut self.modal.overlay {
                                                ov.index = ix;
                                                ov.item_id = Some(id.clone());
                                            }
                                        } else {
                                            self.open_preview(ix, cx);
                                            if let Some(ov) = &mut self.modal.overlay {
                                                ov.mode = mode;
                                                ov.item_id = Some(id.clone());
                                            }
                                        }
                                        if !self
                                            .collection
                                            .selection
                                            .iter()
                                            .any(|selected| selected == &id)
                                        {
                                            self.collection.selection = vec![id];
                                            self.collection.anchor_ix = Some(ix);
                                            self.load_selection();
                                        }
                                    }
                                    None => {
                                        self.dismiss_preview_immediately(cx);
                                        self.collection.selection.clear();
                                        self.collection.anchor_ix = None;
                                        self.collection.sel_item = None;
                                        self.collection.sel_items.clear();
                                    }
                                }
                            }
                            // Ctrl+K 面板确认打开的条目：面板词已在就地结果里落地，这里按 id 打开。
                            if let Some(id) = self.navigation.pending_panel_open.take() {
                                if let Some(ix) =
                                    self.collection.items.iter().position(|i| i.id == id)
                                {
                                    self.collection.selection = vec![id];
                                    self.collection.anchor_ix = Some(ix);
                                    self.load_selection();
                                    self.open_any(ix, window, cx);
                                    cx.notify();
                                } else if !self.navigation.search_text.trim().is_empty()
                                    || !self.navigation.conds.is_empty()
                                    || !matches!(self.navigation.nav, NavSel::All)
                                {
                                    // 正文/批注命中词或筛选条件可能把目标排除在列表外：再清一次
                                    // 筛选/搜索/导航后重查，保留待定位词与高亮，绝不静默丢目标。
                                    self.clear_filters_for_hit_jump();
                                    self.navigation.nav = NavSel::All;
                                    self.apply_inplace_search_text("", window, cx);
                                    self.navigation.pending_panel_open = Some(id);
                                    self.request_query(true);
                                } else if self.navigation.nav != NavSel::Archived {
                                    // 已清空全部过滤仍找不到：再试归档视图一次（外部入口可能指向归档剪藏）。
                                    self.navigation.nav = NavSel::Archived;
                                    self.navigation.pending_panel_open = Some(id);
                                    self.request_query(true);
                                } else {
                                    self.navigation.pending_panel_find = None;
                                    self.navigation.pending_panel_highlight = None;
                                    self.show_notice(crate::i18n::t("该条目被当前筛选排除").into());
                                }
                            }
                            if let Some(scene) = self.showcase_scene.take() {
                                match scene.as_str() {
                                    "gallery" => {
                                        if !self.collection.items.is_empty() {
                                            self.select_index(0, false, cx);
                                        }
                                        self.chrome.inspector_state.force_open(true);
                                        self.chrome
                                            .inspector_spring
                                            .snap(self.chrome.inspector_state.target_width());
                                        self.sync_layout();
                                    }
                                    "settings" => {
                                        // 截图 / 自动化可用 FULLFOLD_SETTINGS_TAB 指定初始页签。
                                        let tab = std::env::var("FULLFOLD_SETTINGS_TAB")
                                            .ok()
                                            .as_deref()
                                            .and_then(ui::settings_modal::settings_tab)
                                            .unwrap_or(ui::settings_modal::SettingsTab::Extension);
                                        self.open_settings(tab, cx);
                                    }
                                    _ => {}
                                }
                                cx.notify();
                            }
                            #[cfg(target_family = "wasm")]
                            crate::web_scene::apply_once(self, window, cx);
                            // 列表首次就绪即初始化 devtools（空库也要写状态）；spec 只应用一次。
                            #[cfg(feature = "devtools")]
                            {
                                devtools::apply_after_list(self, window, cx);
                            }
                            if !self.ready_logged {
                                self.ready_logged = true;
                                println!(
                                    "READY total={} in {}ms proc={}ms",
                                    self.collection.total,
                                    self.boot.elapsed().as_millis(),
                                    boot_perf::ms()
                                );
                            }
                            self.apply_pending_gallery_locate(cx);
                        }
                        Err(e) => {
                            self.presentation.loading.finish(Instant::now());
                            self.presentation.load_error = Some(e.clone());
                            self.presentation.card_exit.clear();
                            self.collection.note_query_applied(generation);
                            self.cancel_clip_reveal();
                            if self.collection.scroll_restore_due(generation) {
                                self.collection.layout_sig = (255, 0, 0, 0, false);
                            }
                            self.show_notice(e);
                        }
                    }
                }
            }
            Msg::QuickJumpDestinations {
                library_stamp,
                request_id,
                result,
            } => {
                if self
                    .navigation
                    .quick_jump_destinations
                    .accept(&library_stamp, request_id, result)
                {
                    cx.notify();
                }
            }
            Msg::Counts(Ok(c)) => {                let inbox = c.inbox;
                self.collection.counts = c;
                if let Ok(mut st) = self.bridge_status.lock() {
                    st.inbox = inbox;
                }
                if self.navigation.landing_pending {
                    self.navigation.landing_pending = false;
                    if inbox > 0 && self.showcase_scene.is_none() {
                        self.navigation.nav = NavSel::Inbox;
                        self.request_query(true);
                        self.hist_push();
                        self.collection.reset_scroll_pending = true;
                    }
                }
            }
            Msg::Tags(Ok(t)) => {
                self.collection.base_tags = t;
                self.reapply_tag_counts();
                // 标签目录刷新后按已有外部索引补齐统一标签计数（不扫盘、不读原件）。
                self.request_external_tag_counts();
            }
            Msg::Folders(Ok(f)) => {
                if let Ok(mut st) = self.bridge_status.lock() {
                    st.folders = f
                        .iter()
                        .map(|fld| fullfold_bridge::BridgeFolder {
                            id: fld.id.clone(),
                            name: fld.name.clone(),
                            parent: fld.parent.clone(),
                            color: fld.color.clone(),
                        })
                        .collect();
                }
                self.collection.folders = f;
            }
            Msg::Counts(Err(e)) | Msg::Tags(Err(e)) | Msg::Folders(Err(e)) => {
                self.show_notice(e);
            }
            Msg::SearchPreviewDetail {
                id,
                library_gen,
                request_id,
                result,
            } => {
                self.apply_search_preview_detail(id, library_gen, request_id, result, cx);
            }
            Msg::Item { id, item, exif } => {
                // 阅读器常开时不受选中门控：导出自动关联后立即回填 Quiet 指针。
                if let (Some(clip), Ok(it)) = (&mut self.clip_reader, &item) {
                    if clip
                        .item
                        .as_ref()
                        .is_some_and(|current| current.id == it.id)
                    {
                        if let Some(current) = clip.item.as_mut() {
                            current.quiet_doc = it.quiet_doc.clone();
                        }
                    }
                }
                if self
                    .collection
                    .selection
                    .first()
                    .map(|s| s == &id)
                    .unwrap_or(false)
                {
                    match item {
                        Ok(mut it) => {
                            // 评分在飞期间，条目加载回包不得用旧评分覆盖乐观值。
                            self.preserve_pending_rating(&mut it);
                            let wants_sources =
                                it.kind == ItemKind::Image && !it.sources.is_empty();
                            let item_id = it.id.clone();
                            self.collection.sel_item = Some((id, it, exif.and_then(|e| e.ok())));
                            if wants_sources {
                                self.request_item_sources(&item_id, cx);
                            } else {
                                self.clip_images.sources.remove(&item_id);
                            }
                        }
                        Err(e) => {
                            self.show_notice(e);
                            self.collection.sel_item = None;
                        }
                    }
                }
            }
            Msg::ArticleMeta { id, result } => {
                self.article_meta_pending.remove(&id);
                match result {
                    Ok((item, dir)) => {
                        let cover = item
                            .cover
                            .as_ref()
                            .and_then(|rel| dir.as_ref().map(|d| d.join(rel.replace('\\', "/"))));
                        let meta = ArticleMeta {
                            author: item.author.clone(),
                            published_at: item.published_at.clone(),
                            reading_min: item.reading_min,
                            source_url: item.source_url.clone(),
                            cover,
                            dir,
                        };
                        if let Some(rd) = &mut self.reader {
                            if rd.id == id {
                                rd.author = meta.author.clone();
                                rd.published_at = meta.published_at.clone();
                                rd.source_url = meta.source_url.clone();
                                rd.reading_min = meta.reading_min;
                                rd.dir = meta.dir.clone();
                                rd.cover = meta.cover.clone();
                            }
                        }
                        self.article_meta.insert(id, Some(meta));
                    }
                    Err(_) => {
                        self.article_meta.insert(id, None);
                    }
                }
                self.ensure_reader_image_overrides(cx);
            }
            Msg::ArticleDoc { id, markdown } => {
                if let Some(rd) = &mut self.reader {
                    if rd.id == id {
                        match markdown {
                            Ok(text) => {
                                rd.markdown = Some(text);
                                rd.error = None;
                            }
                            Err(e) => {
                                rd.markdown = None;
                                rd.error = Some(crate::error_copy::humanize(&e));
                            }
                        }
                    }
                }
                self.ensure_reader_image_overrides(cx);
            }
            Msg::ArticleFull {
                id,
                item,
                dir,
                markdown,
                snapshot,
                snapshot_available,
                quarantine,
                video,
            } => {
                self.apply_article_full(
                    id,
                    item,
                    dir,
                    markdown,
                    snapshot,
                    snapshot_available,
                    quarantine,
                    video,
                    cx,
                );
            }
            Msg::ArticleSnapshot { id, result } => {
                self.apply_article_snapshot(id, result, cx);
            }
            Msg::ArticleImageStatuses {
                library_gen,
                article_id,
                round,
                result,
            } => {
                self.apply_article_image_statuses(library_gen, article_id, round, result, cx);
            }
            Msg::ArticleImageAdopted {
                library_gen,
                request_id,
                article_id,
                dest,
                copy,
                result,
            } => {
                self.apply_article_image_adopted(
                    library_gen,
                    request_id,
                    article_id,
                    dest,
                    copy,
                    result,
                    cx,
                );
            }
            Msg::ArticleImageRestored {
                library_gen,
                request_id,
                article_id,
                dest,
                item_id,
                result,
            } => {
                self.apply_article_image_restored(
                    library_gen,
                    request_id,
                    article_id,
                    dest,
                    item_id,
                    result,
                    cx,
                );
            }
            _ => unreachable!("message dispatched to wrong handler"),
        }
    }
}
