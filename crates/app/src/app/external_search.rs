//! 四来源统一展示：内部图库 + 本机文件夹 / Quiet / Obsidian 外部搜索与合并。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_search::ExternalSearchQuery;

use crate::api::{ExternalItemOrigin, ItemKind, ItemSourceKind, ItemSummary};
use crate::bg::{ExternalSearchRepo, Job, Msg};
use crate::state::external_search::{
    is_external_item_id, merge_external_query_tags, merge_tag_counts, source_kind_for_repo,
    summary_from_hit,
};
use crate::*;

/// 当前筛选条件是否适用于外部图片（外部只按标签/搜索/扩展名/来源过滤；
/// 内部文件夹、颜色、未分类、未标签和文章/视频类型只作用于内部图库）。
pub(crate) fn external_filters_compatible(
    kinds: &[ItemKind],
    folders_empty: bool,
    colors_empty: bool,
    exts: &[String],
    untagged: bool,
    uncategorized: bool,
) -> bool {
    let _ = exts;
    if !folders_empty || !colors_empty || untagged || uncategorized {
        return false;
    }
    if !kinds.is_empty() && !(kinds.len() == 1 && kinds[0] == ItemKind::Image) {
        return false;
    }
    true
}

impl AppView {
    /// 查询入口统一调用：按当前标签/搜索词决定是否展示外部来源并派发后台搜索。
    pub(crate) fn request_external_search(&mut self) {
        #[cfg(target_family = "wasm")]
        {
            self.external_search.begin_round(self.query_gen, false);
            self.merge_collection_items();
            return;
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let Some(lib) = self.lib.clone() else {
                self.external_search.begin_round(self.query_gen, false);
                self.merge_collection_items();
                return;
            };
            let conds = &self.navigation.conds;
            let text = self.navigation.search_text.trim().to_string();
            let nav_tag = match &self.navigation.nav {
                NavSel::Tag(tag) => Some(tag.as_str()),
                _ => None,
            };
            let query_tags = merge_external_query_tags(&conds.tags, nav_tag);
            let sources = conds.sources.clone();
            // 默认「全部图片」不主动列外部；点标签、搜索或显式勾选来源过滤时才启用外部来源。
            let want_filters = !text.is_empty() || !query_tags.is_empty() || !sources.is_empty();
            let compatible = external_filters_compatible(
                &conds.kinds,
                conds.folders.is_empty(),
                conds.colors.is_empty(),
                &conds.exts,
                conds.untagged,
                conds.uncategorized,
            );
            let only_internal =
                !sources.is_empty() && sources.iter().all(|s| *s == ItemSourceKind::Internal);
            let view_ok = self.space == AppSpace::Gallery
                && !self.quiet_gallery_active()
                && !self.fake_backend
                && matches!(self.navigation.nav, NavSel::All | NavSel::Tag(_));
            let active = view_ok && want_filters && compatible && !only_internal;
            let round = self.external_search.begin_round(self.query_gen, active);
            if !active {
                self.merge_collection_items();
                return;
            }
            let allowed_kinds: Vec<ExternalRepoKind> = if sources.is_empty() {
                vec![
                    ExternalRepoKind::Folder,
                    ExternalRepoKind::Quiet,
                    ExternalRepoKind::Obsidian,
                ]
            } else {
                sources
                    .iter()
                    .filter_map(|kind| match kind {
                        ItemSourceKind::Folder => Some(ExternalRepoKind::Folder),
                        ItemSourceKind::Quiet => Some(ExternalRepoKind::Quiet),
                        ItemSourceKind::Obsidian => Some(ExternalRepoKind::Obsidian),
                        ItemSourceKind::Internal => None,
                    })
                    .collect()
            };
            let repos: Vec<ExternalSearchRepo> = self
                .quiet
                .repos
                .iter()
                .filter_map(|repo| {
                    source_kind_for_repo(repo.kind)?;
                    let repo_root = PathBuf::from(&repo.path);
                    let scan_root = if repo.kind == ExternalRepoKind::Obsidian {
                        fullfold_core::external_source::obsidian_scan_root(&repo_root)
                    } else {
                        repo_root.clone()
                    };
                    let available =
                        repo.available && !scan_root.as_os_str().is_empty() && scan_root.is_dir();
                    Some(ExternalSearchRepo {
                        repo_id: repo.id.clone(),
                        repo_name: repo.name.clone(),
                        kind: repo.kind,
                        scan_root,
                        repo_root,
                        available,
                    })
                })
                .collect();
            for repo in repos.iter().filter(|repo| !repo.available) {
                self.external_search.synced_repos.remove(&repo.repo_id);
                self.external_search.sync_inflight.remove(&repo.repo_id);
            }
            let sync_repos: Vec<String> = repos
                .iter()
                .filter(|repo| {
                    repo.available
                        && !self.external_search.synced_repos.contains(&repo.repo_id)
                        && !self.external_search.sync_inflight.contains(&repo.repo_id)
                })
                .map(|repo| repo.repo_id.clone())
                .collect();
            self.external_search
                .sync_inflight
                .extend(sync_repos.iter().cloned());
            let query = ExternalSearchQuery {
                text,
                tags: query_tags,
                kinds: allowed_kinds,
                exts: conds.exts.clone(),
            };
            self.merge_collection_items();
            self.bg.send(Job::ExternalSearch {
                library_root: lib.root,
                generation: self.query_gen,
                round,
                query,
                repos,
                sync_repos,
            });
        }
    }

    /// 后台读取活跃外部来源的已验证标签计数（只查已有索引，不扫盘、不读原件）。
    pub(crate) fn request_external_tag_counts(&mut self) {
        self.collection.tag_counts_generation =
            self.collection.tag_counts_generation.wrapping_add(1);
        let generation = self.collection.tag_counts_generation;
        #[cfg(target_family = "wasm")]
        {
            let _ = generation;
            self.collection.external_tag_counts.clear();
            self.reapply_tag_counts();
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let Some(lib) = self.lib.clone() else {
                self.collection.external_tag_counts.clear();
                self.reapply_tag_counts();
                return;
            };
            if self.fake_backend || self.quiet.repos.is_empty() {
                self.collection.external_tag_counts.clear();
                self.reapply_tag_counts();
                return;
            }
            let repos: Vec<ExternalSearchRepo> = self
                .quiet
                .repos
                .iter()
                .filter_map(|repo| {
                    source_kind_for_repo(repo.kind)?;
                    let repo_root = PathBuf::from(&repo.path);
                    let scan_root = if repo.kind == ExternalRepoKind::Obsidian {
                        fullfold_core::external_source::obsidian_scan_root(&repo_root)
                    } else {
                        repo_root.clone()
                    };
                    let available =
                        repo.available && !scan_root.as_os_str().is_empty() && scan_root.is_dir();
                    Some(ExternalSearchRepo {
                        repo_id: repo.id.clone(),
                        repo_name: repo.name.clone(),
                        kind: repo.kind,
                        scan_root,
                        repo_root,
                        available,
                    })
                })
                .collect();
            self.bg.send(Job::ExternalTagCounts {
                library_root: lib.root,
                generation,
                repos,
            });
        }
    }

    /// 构造当前挂载的外部仓库查询描述（排除 Apple；扫描根/可用性与既有外部搜索一致）。
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn external_search_repos(&self) -> Vec<ExternalSearchRepo> {
        self.quiet
            .repos
            .iter()
            .filter_map(|repo| {
                source_kind_for_repo(repo.kind)?;
                let repo_root = PathBuf::from(&repo.path);
                let scan_root = if repo.kind == ExternalRepoKind::Obsidian {
                    fullfold_core::external_source::obsidian_scan_root(&repo_root)
                } else {
                    repo_root.clone()
                };
                let available =
                    repo.available && !scan_root.as_os_str().is_empty() && scan_root.is_dir();
                Some(ExternalSearchRepo {
                    repo_id: repo.id.clone(),
                    repo_name: repo.name.clone(),
                    kind: repo.kind,
                    scan_root,
                    repo_root,
                    available,
                })
            })
            .collect()
    }

    /// Ctrl+K 面板外部图片查询：只读/按需同步原索引，异步回报；空词或剪藏范围只作废旧请求。
    pub(crate) fn request_panel_external_search(&mut self, text: &str) {
        self.external_search.panel_generation =
            self.external_search.panel_generation.wrapping_add(1);
        let generation = self.external_search.panel_generation;
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            panel.external_generation = generation;
            panel.external_hits.clear();
            panel.external_total = 0;
            panel.external_pending = false;
            panel.rebuild_title_hits();
        }
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = generation;
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let Some(lib) = self.lib.clone() else {
                return;
            };
            if self.fake_backend {
                return;
            }
            let repos = self.external_search_repos();
            if repos.is_empty() {
                return;
            }
            for repo in repos.iter().filter(|repo| !repo.available) {
                self.external_search.synced_repos.remove(&repo.repo_id);
                self.external_search.sync_inflight.remove(&repo.repo_id);
            }
            let sync_repos: Vec<String> = repos
                .iter()
                .filter(|repo| {
                    repo.available
                        && !self.external_search.synced_repos.contains(&repo.repo_id)
                        && !self.external_search.sync_inflight.contains(&repo.repo_id)
                })
                .map(|repo| repo.repo_id.clone())
                .collect();
            self.external_search
                .sync_inflight
                .extend(sync_repos.iter().cloned());
            if let Some(panel) = self.navigation.search_panel.as_mut() {
                panel.external_pending = true;
            }
            self.bg.send(Job::PanelExternalSearch {
                library_root: lib.root,
                generation,
                query: ExternalSearchQuery {
                    text: text.to_string(),
                    tags: Vec::new(),
                    kinds: vec![
                        ExternalRepoKind::Folder,
                        ExternalRepoKind::Quiet,
                        ExternalRepoKind::Obsidian,
                    ],
                    exts: Vec::new(),
                },
                repos,
                sync_repos,
            });
        }
    }

    /// 面板外部图片命中回包：同库同步记录照常保留；面板结果严格按代次/未关闭校验。
    pub(crate) fn handle_panel_external_search_message(
        &mut self,
        msg: Msg,
        cx: &mut Context<Self>,
    ) {
        let Msg::PanelExternalSearchResults {
            library_root,
            generation,
            complete,
            synced_repos,
            result,
        } = msg
        else {
            return;
        };
        let Some(lib_root) = self.lib.as_ref().map(|lib| lib.root.clone()) else {
            return;
        };
        let same_library = lib_root == library_root;
        if same_library {
            let synced_any = !synced_repos.is_empty();
            for repo_id in &synced_repos {
                self.external_search.synced_repos.insert(repo_id.clone());
                self.external_search.sync_inflight.remove(repo_id);
            }
            if complete {
                self.external_search.sync_inflight.clear();
                if synced_any {
                    self.request_external_tag_counts();
                }
            }
        }
        if !same_library {
            return;
        }
        let Some(panel) = self.navigation.search_panel.as_mut() else {
            return;
        };
        if panel.closing || panel.external_generation != generation {
            return;
        }
        match result {
            Ok(page) => {
                let items: Vec<ItemSummary> = page
                    .hits
                    .into_iter()
                    .filter_map(summary_from_hit)
                    .collect();
                panel.external_total = page.total.max(items.len());
                panel.external_hits = items;
            }
            Err(_) => {
                panel.external_total = 0;
                panel.external_hits.clear();
            }
        }
        panel.external_pending = !complete && panel.external_hits.is_empty();
        panel.rebuild_title_hits();
        if panel.selected >= panel.flat_rows() {
            panel.selected = panel.flat_rows().saturating_sub(1);
        }
        cx.notify();
    }

    /// 按内部原始计数与外部已验证计数重算统一标签计数（与当前来源过滤无关）。
    pub(crate) fn reapply_tag_counts(&mut self) {
        let merged = merge_tag_counts(
            &self.collection.base_tags,
            &self.collection.external_tag_counts,
        );
        if let Ok(mut st) = self.bridge_status.lock() {
            st.tags = merged.iter().map(|tc| tc.name.clone()).collect();
        }
        self.collection.tags = merged;
    }

    /// 外部标签计数回包：严格按库根与代次采用，迟到结果丢弃。
    pub(crate) fn handle_external_tag_counts_message(
        &mut self,
        msg: Msg,
        cx: &mut Context<Self>,
    ) {
        let Msg::ExternalTagCounts {
            library_root,
            generation,
            result,
        } = msg
        else {
            return;
        };
        let Some(lib) = &self.lib else {
            return;
        };
        if lib.root != library_root || generation != self.collection.tag_counts_generation {
            return;
        }
        self.collection.external_tag_counts = match result {
            Ok(counts) => counts,
            Err(_) => HashMap::new(),
        };
        self.reapply_tag_counts();
        cx.notify();
    }

    /// 合并内部基线列表与当前外部结果，按来源过滤生成最终列表与总数，保证数量与结果一致。
    pub(crate) fn merge_collection_items(&mut self) {
        let external_active = self.external_search.active
            && self.external_search.generation == self.query_gen;
        let (items, total) = crate::state::external_search::merge_items(
            &self.collection.base_items,
            self.collection.base_total,
            &self.external_search.items,
            &self.navigation.conds.sources,
            external_active,
            self.space == AppSpace::Gallery,
        );
        self.collection.items = Rc::new(items);
        self.collection.total = total;
    }

    /// 后台外部搜索结果回包：严格按库、查询代次、轮次与启用态校验，迟到/过期结果丢弃。
    pub(crate) fn handle_external_search_message(
        &mut self,
        msg: Msg,
        cx: &mut Context<Self>,
    ) {
        let Msg::ExternalSearchResults {
            library_root,
            generation,
            round,
            complete,
            synced_repos,
            result,
        } = msg
        else {
            return;
        };
        let Some(lib_root) = self.lib.as_ref().map(|lib| lib.root.clone()) else {
            return;
        };
        let same_library = lib_root == library_root;
        // 同库同步完成信息即使对应过期查询轮次也保留，避免连续输入/清空搜索后重复全量扫描；
        // 查询结果本身仍严格按代次与轮次丢弃。
        if same_library {
            for repo_id in &synced_repos {
                self.external_search.synced_repos.insert(repo_id.clone());
                self.external_search.sync_inflight.remove(repo_id);
            }
            if complete {
                self.external_search.sync_inflight.clear();
                self.request_external_tag_counts();
            }
        }
        if !same_library
            || generation != self.query_gen
            || round != self.external_search.round
            || !self.external_search.active
        {
            return;
        }
        match result {
            Ok(page) => {
                let items: Vec<ItemSummary> = page
                    .hits
                    .into_iter()
                    .filter_map(summary_from_hit)
                    .collect();
                self.external_search.total = items.len();
                self.external_search.items = Rc::new(items);
            }
            Err(_) => {
                self.external_search.total = 0;
                self.external_search.items = Rc::new(Vec::new());
            }
        }
        self.external_search.pending = !complete;
        self.merge_collection_items();
        let valid: HashSet<&str> = self
            .collection
            .items
            .iter()
            .map(|item| item.id.as_str())
            .collect();
        self.collection
            .selection
            .retain(|id| valid.contains(id.as_str()));
        if self.collection.selection.is_empty() {
            self.collection.sel_item = None;
            self.collection.sel_items.clear();
        }
        self.collection.layout_sig = (255, 0, 0, 0, false);
        self.presentation.roll_total.set(self.collection.total);
        cx.notify();
    }

    /// 外部搜索结果缩略图回包。
    pub(crate) fn handle_external_thumb_message(
        &mut self,
        id: String,
        px: u32,
        path: std::result::Result<PathBuf, String>,
        cx: &mut Context<Self>,
    ) {
        match path {
            Ok(path) => self.library.thumbs.insert(id, px, path),
            Err(_) => self.library.thumbs.mark_failed(&id, px),
        }
        cx.notify();
    }

    /// 外部条目缩略图：只对可见卡片按需请求后台生成（走已有静默缩略图管线）。
    pub(crate) fn external_thumb_for(
        &mut self,
        item: &ItemSummary,
        px: u32,
    ) -> Option<PathBuf> {
        let origin = item.origin.as_ref()?;
        #[cfg(target_family = "wasm")]
        {
            let _ = (origin, px);
            return None;
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let cached = self.library.thumbs.get(&item.id, px);
            let key = (item.id.clone(), px);
            let new_request = cached.is_none()
                && !self.library.thumbs.pending.contains(&key)
                && !self.library.thumbs.failed(&item.id, px);
            if !new_request {
                return cached;
            }
            if !self.library.thumbs.gate.admit(false, THUMB_LOADS_PER_FRAME) {
                return None;
            }
            self.library.thumbs.pending.insert(key);
            let mut source = origin.root.clone();
            for segment in origin.rel.split('/') {
                if !segment.is_empty() {
                    source.push(segment);
                }
            }
            self.bg.send(Job::ExternalThumb {
                id: item.id.clone(),
                source,
                px,
            });
            None
        }
    }

    /// 双击外部搜索结果：跳转到其所属外部仓库并定位/打开该图片（绝不走内部条目操作）。
    pub(crate) fn open_external_result(
        &mut self,
        origin: &ExternalItemOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self
            .quiet
            .repos
            .iter()
            .find(|repo| repo.id == origin.repo_id)
            .cloned()
        else {
            self.show_notice(crate::i18n::t("外部仓库已移除").into());
            return;
        };
        if !repo.available {
            self.show_notice(crate::i18n::t("外部仓库当前不可用").into());
            return;
        }
        let same_repo = matches!(
            &self.navigation.nav,
            NavSel::QuietRepo(current) if current == &repo.id
        );
        if same_repo {
            if let Some(ix) = self.quiet.index_by_key(&origin.rel) {
                self.quiet.pending_reveal = None;
                self.quiet.selection = vec![origin.rel.clone()];
                self.quiet.anchor_rel = Some(origin.rel.clone());
                self.open_quiet_detail(ix, cx);
            } else {
                self.quiet.pending_reveal = Some((repo.id.clone(), origin.rel.clone()));
                self.request_quiet_repo_scan(&repo.id);
            }
        } else {
            self.quiet.pending_reveal = Some((repo.id.clone(), origin.rel.clone()));
            self.set_nav(NavSel::QuietRepo(repo.id), window, cx);
        }
        cx.notify();
    }

    /// 外部条目是否允许进入内部批量/单项操作（外部只读，一律拒绝）。
    pub(crate) fn selection_has_external(&self) -> bool {
        crate::state::external_search::selection_has_external_ids(&self.collection.selection)
    }
}

/// 供布局/渲染判断当前是否在展示外部来源融合结果。
pub(crate) fn external_merge_visible(app: &AppView) -> bool {
    app.external_search.active && !app.external_search.items.is_empty()
}
