//! 统一外部展示：内部图库 + 本机文件夹 / Quiet / Obsidian / Eagle 外部搜索与合并。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_search::ExternalSearchQuery;

use crate::api::{ExternalItemOrigin, ItemKind, ItemSourceKind, ItemSummary};
use crate::bg::{ExternalSearchRepo, Job, Msg};
use crate::state::external_search::{
    is_external_item_id, merge_external_query_tags, pending_sync_repo_ids,
    resolve_external_total, source_kind_for_repo, summary_from_hit, tags_for_space,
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
    /// 记录本批后台成功同步的仓库，并用现有回包标记恢复其可用状态。
    fn record_external_repos_synced(&mut self, synced_repos: &[String]) {
        for repo_id in synced_repos {
            self.external_search.synced_repos.insert(repo_id.clone());
            self.external_search.sync_inflight.remove(repo_id);
            if let Some(repo) = self.quiet.repos.iter_mut().find(|repo| &repo.id == repo_id) {
                repo.available = true;
            }
        }
    }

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
                    ExternalRepoKind::Logseq,
                    ExternalRepoKind::SiYuan,
                    ExternalRepoKind::Screenshots,
                    ExternalRepoKind::Telegram,
                    ExternalRepoKind::Quiet,
                    ExternalRepoKind::Obsidian,
                    ExternalRepoKind::Eagle,
                ]
            } else {
                sources
                    .iter()
                    .flat_map(|kind| match kind {
                        ItemSourceKind::Folder => vec![
                            ExternalRepoKind::Folder,
                            ExternalRepoKind::Logseq,
                            ExternalRepoKind::SiYuan,
                            ExternalRepoKind::Screenshots,
                            ExternalRepoKind::Telegram,
                        ],
                        ItemSourceKind::Quiet => vec![ExternalRepoKind::Quiet],
                        ItemSourceKind::Obsidian => vec![ExternalRepoKind::Obsidian],
                        ItemSourceKind::Eagle => vec![ExternalRepoKind::Eagle],
                        ItemSourceKind::Internal => Vec::new(),
                    })
                    .collect()
            };
            let repos = self.external_search_repos();
            let sync_repos = pending_sync_repo_ids(
                &repos,
                &self.external_search.synced_repos,
                &self.external_search.sync_inflight,
            );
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
            let repos = self.external_search_repos();
            self.bg.send(Job::ExternalTagCounts {
                library_root: lib.root,
                generation,
                repos,
            });
        }
    }

    /// 构造当前挂载的外部仓库候选描述（排除 Apple；只装配扫描根路径，不做任何磁盘探测）。
    ///
    /// 候选根是否可读统一交给后台 `collect_active_external_sources` 用 `is_dir`/`read_dir` 判断。
    /// 网页演示（wasm）没有本地文件系统与外部搜索索引，按平台能力快照返回空集，不提供也不伪造
    /// 外部来源；桌面端行为保持不变。
    pub(crate) fn external_search_repos(&self) -> Vec<ExternalSearchRepo> {
        if crate::platform::caps().is_wasm {
            return Vec::new();
        }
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
                Some(ExternalSearchRepo {
                    repo_id: repo.id.clone(),
                    repo_name: crate::ui::quiet_gallery_view::quiet_repo_display_name(repo),
                    kind: repo.kind,
                    scan_root,
                    repo_root,
                })
            })
            .collect()
    }

    /// Ctrl+K 面板外部图片查询（空词只作废旧请求；空词浏览走 `_allow_empty`）。
    pub(crate) fn request_panel_external_search(&mut self, text: &str) {
        self.request_panel_external_search_inner(text, false);
    }

    /// 空词浏览态（组合筛选/类型/多选）也查询外部索引的全部命中，交由界面同样按真实字段筛选。
    pub(crate) fn request_panel_external_search_allow_empty(&mut self, text: &str) {
        self.request_panel_external_search_inner(text, true);
    }

    fn request_panel_external_search_inner(&mut self, text: &str, allow_empty: bool) {
        self.external_search.panel_generation =
            self.external_search.panel_generation.wrapping_add(1);
        let generation = self.external_search.panel_generation;
        if let Some(panel) = self.navigation.search_panel.as_mut() {
            panel.external_generation = generation;
            panel.external_hits.clear();
            panel.external_total = 0;
            panel.external_pending = false;
            panel.external_error = None;
            panel.offline_repos.clear();
            panel.failed_repos.clear();
            panel.rebuild_title_hits();
        }
        let text = text.trim();
        if text.is_empty() && !allow_empty {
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
            let sync_repos = pending_sync_repo_ids(
                &repos,
                &self.external_search.synced_repos,
                &self.external_search.sync_inflight,
            );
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
                        ExternalRepoKind::Logseq,
                        ExternalRepoKind::SiYuan,
                        ExternalRepoKind::Screenshots,
                        ExternalRepoKind::Telegram,
                        ExternalRepoKind::Quiet,
                        ExternalRepoKind::Obsidian,
                        ExternalRepoKind::Eagle,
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
            offline_repos,
            failed_repos,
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
            self.record_external_repos_synced(&synced_repos);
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
        panel.offline_repos = offline_repos;
        panel.failed_repos = failed_repos;
        match result {
            Ok(page) => {
                let items: Vec<ItemSummary> = page
                    .hits
                    .into_iter()
                    .filter_map(summary_from_hit)
                    .collect();
                let (total, _truncated) = resolve_external_total(page.total, items.len());
                panel.external_total = total;
                panel.external_hits = items;
                panel.external_error = None;
            }
            Err(error) => {
                panel.external_total = 0;
                panel.external_hits.clear();
                panel.external_error = Some(crate::error_copy::humanize(&error));
            }
        }
        panel.external_pending = !complete && panel.external_hits.is_empty();
        panel.rebuild_title_hits();
        panel.settle_return_restore(complete);
        if panel.selected >= panel.flat_rows() {
            panel.selected = panel.flat_rows().saturating_sub(1);
        }
        cx.notify();
    }

    /// 按当前空间重算标签计数：图库合并内部+外部已验证合计；剪藏只用内部原始计数。
    /// 桥状态标签口径跟随空间且不掺入另一空间外部标签；迟到回包始终按“当前空间”重算。
    pub(crate) fn reapply_tag_counts(&mut self) {
        let merged = tags_for_space(
            self.space == AppSpace::Gallery,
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
    /// 返回 diff 级别：同 id 且内容未变时复用旧 `Rc`（不重建列表行）。
    pub(crate) fn merge_collection_items(&mut self) -> crate::state::collection::ListChange {
        let external_active = self.external_search.active
            && self.external_search.generation == self.query_gen;
        let (items, total) = crate::state::external_search::merge_items(
            &self.collection.base_items,
            self.collection.base_total,
            &self.external_search.items,
            self.external_search.total,
            &self.navigation.conds.sources,
            external_active,
            self.space == AppSpace::Gallery,
        );
        let (next, change) = crate::state::collection::apply_list_update(
            &self.collection.items,
            &self.collection.layout_items,
            items,
            self.space,
        );
        self.collection.items = next;
        self.collection.total = total;
        change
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
            self.record_external_repos_synced(&synced_repos);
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
                let (total, truncated) = resolve_external_total(page.total, items.len());
                self.external_search.total = total;
                self.external_search.truncated = truncated;
                self.external_search.items = Rc::new(items);
            }
            Err(_) => {
                self.external_search.total = 0;
                self.external_search.truncated = false;
                self.external_search.items = Rc::new(Vec::new());
            }
        }
        self.external_search.pending = !complete;
        let change = self.merge_collection_items();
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
        if change == crate::state::collection::ListChange::Relayout {
            self.collection.layout_sig = (255, 0, 0, 0, false);
        }
        self.presentation.roll_total.set(self.collection.total);
        cx.notify();
    }

    /// 外部搜索结果缩略图回包：与内部缩略图共用代际校验，清缓存后的迟到回包直接丢弃。
    pub(crate) fn handle_external_thumb_message(
        &mut self,
        id: String,
        px: u32,
        generation: u64,
        path: std::result::Result<PathBuf, String>,
        cx: &mut Context<Self>,
    ) {
        if crate::state::external_search::apply_external_thumb_result(
            &mut self.library.thumbs,
            id,
            px,
            generation,
            path,
        ) {
            cx.notify();
        }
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
                generation: self.library.thumbs.generation(),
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
        // Eagle 不参与后台索引同步：离线恢复后搜索已能按需加载命中，此时进入仓库
        // 由真实扫描重新确认可用性并回写 repo.available，不能被旧离线标记拦住。
        if crate::state::external_search::external_repo_blocks_open(repo.kind, repo.available) {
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
