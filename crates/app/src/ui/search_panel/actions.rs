//! 搜索面板交互动作：查询/范围/类型标签/清空/键盘、打开命中与最近记录。

use web_time::Instant;


use crate::api::{AnnotationHit, BodyHit, FolderHit, ItemKind, ItemSummary};
use crate::{AppSpace, AppView, NavSel};

use super::model::{panel_tab_direction, RecentOpenedEntry, SearchReturnState};
use super::*;

/// 空词浏览态按真实查询分页拉取全库摘要的页大小。
const PANEL_BROWSE_PAGE: usize = 500;

impl AppView {
    pub(super) fn run_search_panel_query(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.navigation.search_panel else { return; };
        panel.v3.return_restore = None;
        panel.reset_results_scroll();
        let (scope, text) = effective_panel_query(&panel.query, panel.scope);
        let text = text.trim().to_string();
        let type_tab = panel.type_tab;
        let previous_annotation_total = panel.annotation_total;
        let previous_folder_total = panel.folder_total;
        panel.text = text.clone();
        panel.queried_text = text.clone();
        panel.selected = 0;
        panel.error = None;
        panel.internal_title_hits.clear();
        panel.internal_title_total = 0;
        panel.external_hits.clear();
        panel.external_total = 0;
        panel.external_pending = false;
        panel.external_error = None;
        panel.offline_repos.clear();
        panel.failed_repos.clear();
        panel.annotation_hits.clear();
        panel.annotation_total = 0;
        panel.folder_hits.clear();
        panel.folder_total = 0;
        panel.v3.checked_ids.clear();
        let browse_active = text.is_empty() && panel.has_browse_criteria();
        // 空词「最近搜索」打开筛选浮层时也预取真实全库命中，保证「查看 N 条结果」与计数同源。
        let browse_loading = text.is_empty() && (browse_active || panel.v3.filters_open);
        if scope == PanelScope::Clips || (text.is_empty() && !browse_loading) {
            panel.source_filter = PanelSourceFilter::All;
        }
        if text.is_empty() && !browse_loading {
            panel.title_hits.clear();
            panel.title_total = 0;
            panel.body_hits.clear();
            panel.body_total = 0;
            cx.notify();
            self.request_panel_external_search("");
            return;
        }
        let scope_filter = scope.scope_filter();
        let base_per_group = PANEL_LIMIT.min(PANEL_GROUP_CAP * 4);
        // 单类型「批注/文件夹」标签需要展示全部命中：按上一轮真实总数请求足够大的页，组头计数不截断。
        let per_group = base_per_group.max(match type_tab {
            PanelType::Annotation => previous_annotation_total,
            PanelType::Folder => previous_folder_total,
            _ => 0,
        });
        let backend = self.bg.shared_backend.lock().ok().and_then(|g| g.clone());
        struct PanelQueryResult {
            titles: Vec<ItemSummary>,
            title_total: usize,
            body_hits: Vec<BodyHit>,
            body_total: usize,
            annotations: Vec<AnnotationHit>,
            annotation_total: usize,
            folders: Vec<FolderHit>,
            folder_total: usize,
        }
        let result: Result<PanelQueryResult, String> = match backend {
            None => Err(crate::i18n::t("尚未打开储存库").to_string()),
            Some(b) if text.is_empty() => {
                // 空词浏览态：按真实查询分页取全库摘要，并同时读取真实批注与文件夹命中。
                let mut items = Vec::new();
                let mut offset = 0usize;
                let mut failed = None;
                loop {
                    match b.query(
                        &crate::api::Filter {
                            scope: scope_filter,
                            ..Default::default()
                        },
                        crate::api::Sort::AddedDesc,
                        offset,
                        PANEL_BROWSE_PAGE,
                    ) {
                        Ok(page) => {
                            let got = page.items.len();
                            items.extend(page.items);
                            offset += got;
                            if got == 0 || offset >= page.total {
                                break;
                            }
                        }
                        Err(e) => {
                            failed = Some(e.to_string());
                            break;
                        }
                    }
                }
                if let Some(e) = failed {
                    Err(e)
                } else {
                    let annotations = b.all_annotations(scope_filter, per_group).map_err(|e| e.to_string());
                    let folders = b.all_folders(scope_filter, per_group).map_err(|e| e.to_string());
                    match (annotations, folders) {
                        (Ok((a, at)), Ok((f, ft))) => {
                            Ok(PanelQueryResult {
                                title_total: items.len(),
                                titles: items,
                                body_hits: Vec::new(),
                                body_total: 0,
                                annotations: a,
                                annotation_total: at,
                                folders: f,
                                folder_total: ft,
                            })
                        }
                        (Err(e), _) | (_, Err(e)) => Err(e),
                    }
                }
            }
            Some(b) => b
                .search_groups(&text, scope_filter, per_group)
                .map(|g| PanelQueryResult {
                    titles: g.title_hits,
                    title_total: g.title_total,
                    body_hits: g.body_hits,
                    body_total: g.body_total,
                    annotations: g.annotation_hits,
                    annotation_total: g.annotation_total,
                    folders: g.folder_hits,
                    folder_total: g.folder_total,
                })
                .map_err(|e| e.to_string()),
        };
        let Some(panel) = &mut self.navigation.search_panel else { return; };
        match result {
            Ok(groups) => {
                panel.internal_title_total = groups.title_total;
                panel.internal_title_hits = groups.titles;
                panel.body_total = groups.body_total;
                panel.body_hits = groups.body_hits;
                panel.annotation_hits = groups.annotations;
                panel.annotation_total = groups.annotation_total;
                panel.folder_hits = groups.folders;
                panel.folder_total = groups.folder_total;
            }
            Err(e) => {
                panel.error = Some(e);
                panel.internal_title_hits.clear();
                panel.internal_title_total = 0;
                panel.body_hits.clear();
                panel.body_total = 0;
                panel.annotation_hits.clear();
                panel.annotation_total = 0;
                panel.folder_hits.clear();
                panel.folder_total = 0;
            }
        }
        panel.rebuild_title_hits();
        if panel.selected >= panel.flat_rows() {
            panel.selected = panel.flat_rows().saturating_sub(1);
        }
        cx.notify();
        if text.is_empty() {
            if browse_loading && scope != PanelScope::Clips {
                self.request_panel_external_search_allow_empty("");
            } else {
                self.request_panel_external_search("");
            }
        } else {
            self.request_panel_external_search(text.as_str());
        }
        cx.notify();
    }

    /// 组合筛选 / 来源筛选变更后的统一刷新：空词浏览态重查真实全库，非空词立即重算可见集合。
    pub(super) fn refresh_search_panel_filter_results(&mut self, cx: &mut Context<Self>) {
        let empty_text = self.navigation.search_panel.as_ref().is_some_and(|panel| {
            effective_panel_query(&panel.query, panel.scope).1.trim().is_empty()
        });
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            let source_all = panel.source_filter == PanelSourceFilter::All;
            if let Some(prev) = panel.v3.take_image_filter_tab_restore(empty_text, source_all) {
                panel.type_tab = prev;
                panel.selected = 0;
            }
        }
        if empty_text {
            self.run_search_panel_query(cx);
        } else {
            if let Some(panel) = self.navigation.search_panel.as_mut() {
                panel.reset_results_scroll();
                panel.rebuild_title_hits();
                if panel.selected >= panel.flat_rows() {
                    panel.selected = panel.flat_rows().saturating_sub(1);
                }
            }
            cx.notify();
        }
    }

    pub fn move_search_panel_selection(&mut self, dir: i32, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.navigation.search_panel else { return; };
        let rows = panel.flat_rows();
        if rows == 0 {
            return;
        }
        let cur = panel.selected.min(rows - 1) as i32;
        panel.selected = (cur + dir).clamp(0, rows as i32 - 1) as usize;
        cx.notify();
    }

    /// 点击分类标签：切换可见类型（多选只在图片标签保留；空词浏览态加载真实全库，非空词不重发查询）。
    pub fn set_search_panel_type(&mut self, tab: PanelType, cx: &mut Context<Self>) {
        let Some(panel) = self.navigation.search_panel.as_mut() else { return; };
        if panel.type_tab == tab {
            return;
        }
        let empty_query = effective_panel_query(&panel.query, panel.scope).1.trim().is_empty();
        let needs_more = (tab == PanelType::Annotation && panel.annotation_total > panel.annotation_hits.len())
            || (tab == PanelType::Folder && panel.folder_total > panel.folder_hits.len());
        panel.v3.clear_image_filter_tab();
        panel.type_tab = tab;
        if panel.v3.multi_mode && tab != PanelType::Image {
            panel.v3.multi_mode = false;
            panel.v3.checked_ids.clear();
        }
        panel.v3.batch_popup = None;
        panel.v3.filters_open = false;
        panel.v3.source_menu_open = false;
        panel.selected = 0;
        if empty_query || needs_more {
            self.run_search_panel_query(cx);
            return;
        }
        panel.reset_results_scroll();
        panel.rebuild_title_hits();
        cx.notify();
    }

    pub(super) fn toggle_search_panel_preview(&mut self, cx: &mut Context<Self>) {
        let allow = self.viewport_w >= v3::SPLIT_MIN_VIEWPORT_W;
        let Some(panel) = self.navigation.search_panel.as_mut() else { return; };
        if !allow || panel.flat_rows() == 0 {
            return;
        }
        panel.v3.preview_open = !panel.v3.preview_open;
        cx.notify();
    }

    /// 点击范围开关（兼容旧范围入口/devtools）：清掉冲突前缀、切换范围并立即重查。
    pub fn set_search_panel_scope(
        &mut self,
        scope: PanelScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.navigation.search_panel.as_mut() else { return; };
        let next_query = if parse_panel_query(&panel.query).0 == PanelScope::All {
            panel.query.clone()
        } else {
            scope_switch_query(&panel.query).trim().to_string()
        };
        panel.scope = scope;
        panel.v3.clear_image_filter_tab();
        panel.type_tab = match scope {
            PanelScope::Images => PanelType::Image,
            _ => PanelType::All,
        };
        panel.query = next_query.clone();
        panel.debounce_at = None;
        let input = panel.input.clone();
        input.update(cx, |state, cx| state.set_value(next_query, window, cx));
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        self.run_search_panel_query(cx);
    }

    pub fn cycle_search_panel_scope(
        &mut self,
        dir: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.navigation.search_panel.as_ref() else { return; };
        let current = effective_panel_query(&panel.query, panel.scope).0;
        self.set_search_panel_scope(current.cycle(dir), window, cx);
    }

    pub(crate) fn handle_search_panel_tab(
        &mut self,
        dir: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.navigation.search_panel else { return false; };
        if panel.closing
            || panel.input.read(cx).is_composing()
            || panel.v3.filters_open
            || panel.v3.batch_popup.is_some()
            || panel.v3.source_menu_open
        {
            return true;
        }
        self.cycle_search_panel_scope(dir, window, cx);
        true
    }

    /// 清空输入但保持焦点；所有条件与类型标签一并归零，空态立即收成单行。
    pub fn clear_search_panel_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reduce_motion = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        let Some(panel) = self.navigation.search_panel.as_mut() else { return; };
        panel.query.clear();
        panel.scope = PanelScope::All;
        panel.type_tab = PanelType::All;
        panel.v3.reset_on_clear();
        sync_search_panel_expand(&mut panel.v3, false, reduce_motion, Instant::now());
        panel.text.clear();
        panel.queried_text.clear();
        panel.debounce_at = None;
        panel.selected = 0;
        panel.title_hits.clear();
        panel.title_total = 0;
        panel.internal_title_hits.clear();
        panel.internal_title_total = 0;
        panel.external_hits.clear();
        panel.external_total = 0;
        panel.external_pending = false;
        panel.external_error = None;
        panel.offline_repos.clear();
        panel.failed_repos.clear();
        panel.source_filter = PanelSourceFilter::All;
        panel.body_hits.clear();
        panel.body_total = 0;
        panel.annotation_hits.clear();
        panel.annotation_total = 0;
        panel.folder_hits.clear();
        panel.folder_total = 0;
        panel.error = None;
        let input = panel.input.clone();
        input.update(cx, |state, cx| state.set_value("", window, cx));
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        self.request_panel_external_search("");
        cx.notify();
    }

    /// 面板按键统一入口（shell capture 与全局兜底共用）。返回 true 表示已消费。
    pub fn handle_search_panel_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.navigation.search_panel else { return false; };
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        if matches!(
            self.navigation.inspector_popover,
            Some(crate::ui::inspector::popovers::InspectorPopover::ImageExport { .. })
        ) {
            let composing = panel.input.read(cx).is_composing();
            if !ev.is_held
                && key == "escape"
                && !mods.shift
                && !mods.control
                && !mods.platform
                && !mods.alt
                && !composing
            {
                self.close_inspector_popover(cx);
            }
            // 导出浮层在最上层：其余按键不穿透到搜索输入/结果，保留现场。
            return true;
        }
        if self.shortcut_matches("search.panel", key, mods) {
            self.close_search_panel(window, cx);
            return true;
        }
        let consumed = panel.ime_key_consumed.replace(false);
        let composing = panel.input.read(cx).is_composing();
        let closing = panel.closing;
        let modifiers = mods.shift || mods.control || mods.platform || mods.alt;
        let cmd_only = (mods.control || mods.platform) && !mods.shift && !mods.alt;

        if panel.v3.batch_popup.is_some() {
            if !ev.is_held && !modifiers && key == "escape" {
                self.close_search_batch_popup(window, cx);
                return true;
            }
            if !ev.is_held && !modifiers && matches!(key, "enter" | "return") {
                if !composing {
                    self.confirm_search_batch_popup(window, cx);
                }
                return true;
            }
            // 其余按键交给批量输入框（输入/删除/移动光标）。
            return false;
        }

        if key == "tab" {
            if consumed || closing {
                return true;
            }
            if panel.v3.filters_open || panel.v3.source_menu_open {
                return true;
            }
            if let Some(dir) = panel_tab_direction(key, mods.shift, composing, closing, ev.is_held, mods.control || mods.platform, mods.alt) {
                self.cycle_search_panel_scope(dir, window, cx);
            }
            return true;
        }

        let popup_open = panel.v3.filters_open || panel.v3.source_menu_open;
        if popup_open {
            if !consumed && !composing && !closing && !ev.is_held && !modifiers && key == "escape" {
                if let Some(panel) = self.navigation.search_panel.as_mut() {
                    panel.v3.filters_open = false;
                    panel.v3.source_menu_open = false;
                }
                if let Some(panel) = self.navigation.search_panel.as_ref() {
                    let fh = panel.input.read(cx).focus_handle(cx);
                    fh.focus(window, cx);
                }
                cx.notify();
                return true;
            }
            // 浮层展开时不让方向键/回车穿透打开结果；其它按键仍可继续输入。
            return matches!(key, "up" | "down" | "enter" | "return" | "escape");
        }

        if cmd_only && !ev.is_held && key.eq_ignore_ascii_case("p") {
            self.toggle_search_panel_preview(cx);
            return true;
        }

        if !matches!(key, "escape" | "enter" | "return" | "up" | "down") {
            return false;
        }
        if consumed || composing || closing || ev.is_held || modifiers {
            return true;
        }
        match key {
            "escape" => {
                let split_visible = self.navigation.search_panel.as_ref().is_some_and(|p| {
                    preview::search_split_visible(
                        p.v3.expanded,
                        p.v3.preview_open,
                        p.flat_rows(),
                        self.viewport_w,
                    )
                });
                if split_visible {
                    if let Some(p) = self.navigation.search_panel.as_mut() {
                        p.v3.preview_open = false;
                    }
                    cx.notify();
                } else {
                    self.close_search_panel(window, cx);
                }
            }
            "up" => self.move_search_panel_selection(-1, cx),
            "down" => self.move_search_panel_selection(1, cx),
            "enter" | "return" => self.activate_search_panel(window, cx),
            _ => {}
        }
        true
    }

    pub(crate) fn activate_search_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &self.navigation.search_panel else { return; };
        let rows = panel.flat_rows();
        if rows == 0 {
            return;
        }
        let flat = panel.selected.min(rows - 1);
        if panel.v3.multi_mode {
            // 多选态 Enter 与点击结果行一致：切换当前选中图片的勾选，不打开命中。
            let id = match panel.hit_at(flat) {
                Some(PanelHit::Title(item)) if item.kind == ItemKind::Image => item.id.clone(),
                _ => return,
            };
            if let Some(panel) = self.navigation.search_panel.as_mut() {
                toggle_checked_id(&mut panel.v3.checked_ids, &id);
            }
            cx.notify();
            return;
        }
        self.panel_open_hit(flat, window, cx);
    }

    /// 打开一条命中：标题命中按原逻辑直接开/挂起；正文命中打开剪藏并定位。
    pub fn panel_open_hit(&mut self, flat: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &self.navigation.search_panel else { return; };
        let text = panel.text.clone();
        let raw = panel.query.clone();
        enum OwnedHit {
            Title(ItemSummary),
            Body(BodyHit),
            Annotation(AnnotationHit),
            Folder(FolderHit),
        }
        let hit = match panel.hit_at(flat) {
            Some(PanelHit::Title(item)) => OwnedHit::Title(item.clone()),
            Some(PanelHit::Body(body)) => OwnedHit::Body(body.clone()),
            Some(PanelHit::Annotation(hit)) => OwnedHit::Annotation(hit.clone()),
            Some(PanelHit::Folder(folder)) => OwnedHit::Folder(folder.clone()),
            None => return,
        };
        let return_state = SearchReturnState::capture(panel, flat);
        self.push_panel_recent(raw);
        let recent_entry = match &hit {
            OwnedHit::Title(item) => RecentOpenedEntry::Item(item.clone()),
            OwnedHit::Body(body) => RecentOpenedEntry::Body(body.clone()),
            OwnedHit::Annotation(hit) => RecentOpenedEntry::Annotation(hit.clone()),
            OwnedHit::Folder(folder) => RecentOpenedEntry::Folder(folder.clone()),
        };
        self.record_recent_opened(recent_entry);
        self.navigation.last_search_return = return_state;
        // 打开动作立即收起面板：避免收场动画期间键入漏进就地搜索框，并把焦点还给主网格。
        self.navigation.search_panel = None;
        self.grid_focus.focus(window, cx);
        match hit {
            OwnedHit::Title(item) => self.open_search_title_item(item, &text, window, cx),
            OwnedHit::Body(body) => self.open_search_body_hit(body, &text, window, cx),
            OwnedHit::Annotation(hit) => self.open_search_annotation_hit(hit, window, cx),
            OwnedHit::Folder(folder) => self.open_search_folder_hit(folder, window, cx),
        }
    }

    pub(super) fn open_search_title_item(
        &mut self,
        item: ItemSummary,
        locate_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(origin) = item.origin.clone() {
            if self.space != AppSpace::Gallery {
                self.set_space(AppSpace::Gallery, window, cx);
            }
            self.open_external_result(&origin, window, cx);
            cx.notify();
            return;
        }
        let target = match item.kind {
            ItemKind::Image => AppSpace::Gallery,
            _ => AppSpace::Clips,
        };
        if target == self.space {
            if let Some(ix) = self.collection.items.iter().position(|i| i.id == item.id) {
                self.collection.selection = vec![self.collection.items[ix].id.clone()];
                self.collection.anchor_ix = Some(ix);
                self.load_selection();
                self.open_any(ix, window, cx);
                cx.notify();
                return;
            }
            self.clear_filters_for_hit_jump();
            if !locate_text.is_empty() {
                self.apply_inplace_search_text(locate_text, window, cx);
            }
            self.navigation.pending_panel_open = Some(item.id);
            self.request_query(true);
            cx.notify();
            return;
        }
        if !locate_text.is_empty() {
            self.apply_inplace_search_text(locate_text, window, cx);
        }
        self.clear_filters_for_hit_jump();
        self.navigation.pending_panel_open = Some(item.id);
        self.set_space(target, window, cx);
        cx.notify();
    }

    pub(super) fn open_search_body_hit(
        &mut self,
        body: BodyHit,
        locate_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !locate_text.is_empty() {
            self.navigation.pending_panel_find = Some(locate_text.to_string());
        }
        if self.space == AppSpace::Clips {
            if let Some(ix) = self.collection.items.iter().position(|i| i.id == body.id) {
                self.collection.selection = vec![self.collection.items[ix].id.clone()];
                self.collection.anchor_ix = Some(ix);
                self.load_selection();
                self.open_any(ix, window, cx);
                cx.notify();
                return;
            }
        }
        if !locate_text.is_empty() {
            self.apply_inplace_search_text(locate_text, window, cx);
        }
        self.clear_filters_for_hit_jump();
        self.navigation.pending_panel_open = Some(body.id);
        if self.space != AppSpace::Clips {
            self.set_space(AppSpace::Clips, window, cx);
        }
        self.request_query(true);
        cx.notify();
    }

    /// 打开批注命中：跳转到所属剪藏并在阅读器里定位到对应高亮/批注。
    pub(super) fn open_search_annotation_hit(
        &mut self,
        hit: AnnotationHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigation.pending_panel_highlight = Some(hit.highlight_id.clone());
        self.navigation.pending_panel_find = None;
        if self.space == AppSpace::Clips {
            if let Some(ix) = self.collection.items.iter().position(|i| i.id == hit.item_id) {
                self.collection.selection = vec![self.collection.items[ix].id.clone()];
                self.collection.anchor_ix = Some(ix);
                self.load_selection();
                self.open_any(ix, window, cx);
                cx.notify();
                return;
            }
        }
        self.clear_filters_for_hit_jump();
        self.navigation.pending_panel_open = Some(hit.item_id);
        if self.space != AppSpace::Clips {
            self.set_space(AppSpace::Clips, window, cx);
        }
        self.request_query(true);
        cx.notify();
    }

    /// 打开文件夹命中：回到图库并进入该真实文件夹视图。
    pub(super) fn open_search_folder_hit(
        &mut self,
        folder: FolderHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = match folder.scope {
            crate::api::ScopeFilter::Gallery => AppSpace::Gallery,
            crate::api::ScopeFilter::Clips => AppSpace::Clips,
        };
        if self.space != target {
            self.navigation.pending_panel_highlight = None;
            self.navigation.pending_panel_find = None;
            self.set_space(target, window, cx);
        }
        self.clear_filters_for_hit_jump();
        self.set_nav(NavSel::Folder(folder.id), window, cx);
        cx.notify();
    }

    pub(super) fn clear_filters_for_hit_jump(&mut self) {
        self.leave_clip_images_view();
        if matches!(
            self.navigation.nav,
            NavSel::Unread
                | NavSel::Inbox
                | NavSel::Archived
                | NavSel::Highlighted
                | NavSel::Uncategorized
                | NavSel::Untagged
                | NavSel::Tag(_)
                | NavSel::Folder(_)
        ) {
            self.navigation.nav = NavSel::All;
        }
        self.navigation.conds.clear();
    }

    pub fn apply_inplace_search_text(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigation.search_text = text.to_string();
        self.navigation.search_dirty_at = Some(Instant::now());
        let input = self.navigation.search.clone();
        input.update(cx, |state, cx| state.set_value(text, window, cx));
    }

    fn push_panel_recent(&mut self, raw: String) {
        let (_, text) = parse_panel_query(&raw);
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let entry = raw.trim().to_string();
        self.navigation.panel_recents.retain(|r| r != &entry);
        self.navigation.panel_recents.insert(0, entry);
        self.navigation.panel_recents.truncate(PANEL_RECENT_MAX);
    }

    /// 外部写回输入框并立即查询（devtools / 最近搜索词共用）。
    pub fn search_panel_set_query(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.navigation.search_panel.as_mut() else { return; };
        panel.query = text.to_string();
        panel.v3.history_open = false;
        panel.v3.clear_image_filter_tab();
        panel.debounce_at = None;
        let rm = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        let want = search_panel_should_expand(
            text,
            panel.scope,
            false,
            false,
            panel.has_browse_criteria(),
            panel.v3.expanded,
        );
        sync_search_panel_expand(&mut panel.v3, want, rm, Instant::now());
        let input = panel.input.clone();
        input.update(cx, |state, cx| state.set_value(text, window, cx));
        self.run_search_panel_query(cx);
    }
}
