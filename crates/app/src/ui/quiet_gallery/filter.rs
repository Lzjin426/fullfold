//! 外部 Folder 跨目录标签筛选：视图身份映射、后台请求、结果落地与清除恢复。

use super::*;
use crate::bg::{ExternalFolderFilterSource, Job};
use crate::state::quiet::QuietState;
use crate::state::quiet_folder_filter::{
    QUIET_FILTER_BAR_H, QuietFilterItem, QuietFilterSaved, QuietFolderFilterState,
    filter_reply_is_current, folder_source_id, mounted_folder_filter_sources,
    normalize_selected_tags,
};

/// 当前外部图片的归属（来源 + 相对路径；筛选模式下可属于另一已挂载 Folder）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuietItemOwner {
    pub(crate) repo_id: String,
    pub(crate) source_id: String,
    pub(crate) root: PathBuf,
    /// 所属外部仓库类型（Folder / Quiet / Obsidian；Apple 照片不支持 Fullfold 标签）。
    pub(crate) kind: ExternalRepoKind,
}

impl QuietItemOwner {
    /// 是否允许使用 Fullfold 图库标签（Folder / Quiet / Obsidian；排除 Apple 照片与 Eagle 来源标签）。
    pub(crate) fn taggable(&self) -> bool {
        crate::state::external_search::repo_kind_supports_local_tags(self.kind)
    }
}

impl QuietState {
    pub(crate) fn folder_filter_active(&self) -> bool {
        self.folder_filter.active()
    }

    pub(crate) fn folder_filter_results_applied(&self) -> bool {
        self.folder_filter.tag_results_applied()
    }

    fn folder_tag_filter_results_applied(&self) -> bool {
        self.folder_filter.tag_results_applied()
    }

    /// 当前视图第 `ix` 项的稳定身份：筛选模式用来源+相对路径复合键；原目录保持 rel。
    pub(crate) fn item_key(&self, ix: usize) -> Option<String> {
        if self.folder_tag_filter_results_applied() {
            self.folder_filter.items.get(ix).map(|item| item.key.clone())
        } else {
            self.flat.get(ix).map(|image| image.rel.clone())
        }
    }

    /// 当前视图第 `ix` 项所属来源根；筛选模式逐项取，原目录共用活动仓库根。
    pub(crate) fn item_root(&self, ix: usize) -> Option<PathBuf> {
        if self.folder_tag_filter_results_applied() {
            self.folder_filter.items.get(ix).map(|item| item.root.clone())
        } else {
            self.root.clone()
        }
    }

    /// 当前视图第 `ix` 项所属仓库/来源信息（仅 Folder 仓库可作为标签操作来源）。
    pub(crate) fn item_owner(&self, ix: usize) -> Option<QuietItemOwner> {
        if self.folder_tag_filter_results_applied() {
            let item = self.folder_filter.items.get(ix)?;
            let kind = self
                .repos
                .iter()
                .find(|repo| repo.id == item.repo_id)
                .map(|repo| repo.kind)
                .unwrap_or(ExternalRepoKind::Folder);
            return Some(QuietItemOwner {
                repo_id: item.repo_id.clone(),
                source_id: item.source_id.clone(),
                root: item.root.clone(),
                kind,
            });
        }
        let repo = self
            .loaded_repo
            .as_deref()
            .and_then(|id| self.repos.iter().find(|repo| repo.id == id))?;
        let root = self.root.clone()?;
        Some(QuietItemOwner {
            repo_id: repo.id.clone(),
            source_id: folder_source_id(&root),
            root,
            kind: repo.kind,
        })
    }

    pub(crate) fn index_by_key(&self, key: &str) -> Option<usize> {
        if self.folder_tag_filter_results_applied() {
            self.folder_filter.items.iter().position(|item| item.key == key)
        } else {
            self.flat.iter().position(|image| image.rel == key)
        }
    }

    /// 按绝对路径定位当前视图中的图片（携带每项自己的来源根，跨目录同名不串）。
    pub(crate) fn index_by_abs(&self, abs: &Path) -> Option<usize> {
        self.flat.iter().enumerate().find_map(|(ix, image)| {
            let root = self.item_root(ix)?;
            (image.abs_path(&root) == abs).then_some(ix)
        })
    }

    /// 当前选中项对应的视图下标（selection 存的是 `item_key`）。
    pub(crate) fn selected_indices(&self) -> Vec<usize> {
        self.selection
            .iter()
            .filter_map(|key| self.index_by_key(key))
            .collect()
    }

    pub(crate) fn selected_single_index(&self) -> Option<usize> {
        if self.selection.len() != 1 {
            return None;
        }
        self.index_by_key(&self.selection[0])
    }

    /// 当前跨目录筛选的原始目录快照需要随扫描结果更新，保持“清除后可恢复”的清单同轮；
    /// 已落地的筛选结果（flat/items）保持原样，未落地时用新原目录清单等待回包。
    /// 返回 `true` 表示当前展示已切换为筛选结果。
    pub(crate) fn apply_folder_filter_hits(
        &mut self,
        hits: Vec<crate::bg::ExternalFolderFilterHit>,
    ) -> bool {
        let mut items = Vec::with_capacity(hits.len());
        let mut images = Vec::with_capacity(hits.len());
        for hit in hits {
            // 只接受仍已挂载且可用的 Folder 仓库，且当前路径与来源标识一致。
            let Some(repo) = self.repos.iter().find(|repo| {
                repo.id == hit.repo_id
                    && repo.kind == ExternalRepoKind::Folder
                    && repo.available
            }) else {
                continue;
            };
            let root = PathBuf::from(&repo.path);
            if folder_source_id(&root) != hit.source_id {
                continue;
            }
            let key = format!("{}|{}", hit.source_id, hit.image.rel);
            items.push(QuietFilterItem {
                key,
                repo_id: hit.repo_id,
                source_id: hit.source_id,
                root,
                rel: hit.image.rel.clone(),
            });
            images.push(hit.image);
        }
        let scroll = self.folder_filter.pending_scroll.take().unwrap_or(0.0);
        self.set_flat(Rc::new(images));
        self.owners = Rc::new(HashMap::new());
        self.folder_filter.items = items;
        self.folder_filter.results_applied = true;
        self.external_tags.clear();
        self.pending_scroll_y = Some(scroll);
        self.bump_layout();
        self.clamp_selection();
        true
    }
}

impl AppView {
    fn quiet_folder_view_active(&self) -> bool {
        self.quiet_gallery_active()
            && self
                .active_quiet_repo()
                .is_some_and(|repo| {
                    repo.kind == ExternalRepoKind::Folder
                        && self.quiet.loaded_repo.as_deref() == Some(repo.id.as_str())
                })
    }

    /// 当前扫描阶段是否允许跨目录筛选展示：首扫骨架期可启动并保留到扫描落地，
    /// 已暂停/错误/隐藏态不再暴露无效筛选入口。
    fn quiet_folder_filter_phase_allowed(&self) -> bool {
        matches!(
            self.quiet.phase,
            QuietGalleryPhase::Ready(_) | QuietGalleryPhase::Loading
        )
    }

    /// 当前是否处于已载入完成的 Eagle 只读仓库视图。
    pub(crate) fn quiet_eagle_view_active(&self) -> bool {
        self.quiet_gallery_active()
            && self
                .active_quiet_repo()
                .is_some_and(|repo| {
                    repo.kind == ExternalRepoKind::Eagle
                        && self.quiet.loaded_repo.as_deref() == Some(repo.id.as_str())
                })
    }

    /// 选择 Eagle 文件夹范围（`None` = 全部）：只在当前内存目录的可见树内筛选，
    /// 不读盘、不写索引；复用原目录快照与顶部范围条，清除时恢复原列表与位置。
    pub(crate) fn select_eagle_folder(
        &mut self,
        folder_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !self.quiet_eagle_view_active() || self.fake_backend {
            return;
        }
        let Some(folder_id) = folder_id else {
            self.close_popup();
            self.clear_quiet_folder_filter(cx);
            return;
        };
        let Some(nav) = self.quiet.eagle_folders.clone() else {
            self.show_notice(crate::i18n::t("Eagle 文件夹目录尚未就绪").to_string());
            return;
        };
        let Some(scope) = nav.find_scope(&folder_id) else {
            self.show_notice(crate::i18n::t("该 Eagle 文件夹不可用或未公开显示").to_string());
            return;
        };
        if self
            .quiet
            .folder_filter
            .eagle_folder
            .as_ref()
            .is_some_and(|current| current.id == scope.id)
        {
            return;
        }
        if self.quiet.folder_filter.active()
            && self.quiet.folder_filter.eagle_folder.is_none()
        {
            self.cancel_quiet_folder_filter_restoring();
        }
        let eagle_filter_active = self.quiet.folder_filter.active();
        let base = if eagle_filter_active {
            self.quiet
                .folder_filter
                .saved
                .as_ref()
                .map(|saved| Rc::clone(&saved.flat))
                .unwrap_or_else(|| Rc::clone(&self.quiet.flat))
        } else {
            let scroll_y = self.quiet.scroll_top();
            self.quiet.folder_filter.saved = Some(QuietFilterSaved {
                flat: Rc::clone(&self.quiet.flat),
                owners: Rc::clone(&self.quiet.owners),
                selection: self.quiet.selection.clone(),
                anchor_rel: self.quiet.anchor_rel.clone(),
                scroll_y,
            });
            Rc::clone(&self.quiet.flat)
        };
        let Some(images) = nav.images_in_folder(&base, &folder_id) else {
            if !eagle_filter_active {
                self.quiet.folder_filter.reset();
            }
            self.show_notice(crate::i18n::t("该 Eagle 文件夹不可用或未公开显示").to_string());
            return;
        };
        self.quiet.set_flat(Rc::new(images));
        self.quiet.owners = Rc::new(HashMap::new());
        self.quiet.folder_filter.items.clear();
        self.quiet.folder_filter.selected_tags.clear();
        self.quiet.folder_filter.results_applied = true;
        self.quiet.folder_filter.pending = false;
        self.quiet.folder_filter.pending_scroll = None;
        self.quiet.folder_filter.eagle_folder = Some(scope);
        self.quiet
            .selection
            .retain(|key| self.quiet.flat.iter().any(|image| &image.rel == key));
        if let Some(anchor) = &self.quiet.anchor_rel
            && !self.quiet.flat.iter().any(|image| &image.rel == anchor)
        {
            self.quiet.anchor_rel = None;
        }
        self.quiet.pending_scroll_y = Some(0.0);
        self.quiet.bump_layout();
        self.quiet.clamp_selection();
        self.show_notice(crate::i18n::t("正在浏览 Eagle 文件夹").to_string());
        cx.notify();
    }

    /// 点击筛选浮层里的标签：追加/移除后发起新一轮（全部取消等于清除筛选）。
    pub(crate) fn toggle_quiet_folder_filter_tag(
        &mut self,
        tag: &str,
        cx: &mut Context<Self>,
    ) {
        let mut tags = self.quiet.folder_filter.selected_tags.clone();
        let normalized = tag.trim().trim_start_matches('#').trim().to_lowercase();
        if normalized.is_empty() {
            return;
        }
        if let Some(pos) = tags.iter().position(|existing| existing == &normalized) {
            tags.remove(pos);
        } else {
            tags.push(normalized);
        }
        if tags.is_empty() {
            self.clear_quiet_folder_filter(cx);
        } else {
            self.start_quiet_folder_filter(tags, None, cx);
        }
    }

    /// 发起/重跑跨文件夹筛选：仅在已挂载可用 Folder 范围内，不扫描目录、不读文件。
    pub(crate) fn start_quiet_folder_filter(
        &mut self,
        tags: Vec<String>,
        keep_scroll: Option<f32>,
        cx: &mut Context<Self>,
    ) {
        if !self.quiet_folder_view_active() || self.fake_backend {
            return;
        }
        if !self.quiet_folder_filter_phase_allowed() {
            self.quiet.folder_filter.reset();
            return;
        }
        let tags = normalize_selected_tags(&tags);
        if tags.is_empty() {
            self.clear_quiet_folder_filter(cx);
            return;
        }
        let Some(library_root) = self.lib.as_ref().map(|lib| lib.root.clone()) else {
            return;
        };
        let sources = mounted_folder_filter_sources(&self.quiet.repos);
        if sources.is_empty() {
            self.show_notice(crate::i18n::t("没有可筛选的已挂载文件夹").to_string());
            self.clear_quiet_folder_filter(cx);
            return;
        }
        if !self.quiet.folder_filter.active() {
            let scroll_y = self.quiet.scroll_top();
            self.quiet.folder_filter.saved = Some(QuietFilterSaved {
                flat: Rc::clone(&self.quiet.flat),
                owners: Rc::clone(&self.quiet.owners),
                selection: self.quiet.selection.clone(),
                anchor_rel: self.quiet.anchor_rel.clone(),
                scroll_y,
            });
            // 筛选范围栏出现会改变顶部安全区，立即重排；结果落地后再置顶/恢复位置。
            self.quiet.bump_layout();
        }
        let round = self.quiet.folder_filter.begin_round(&tags, keep_scroll);
        let job_sources: Vec<ExternalFolderFilterSource> = sources
            .into_iter()
            .map(|source| ExternalFolderFilterSource {
                repo_id: source.repo_id,
                source_id: source.source_id,
                root: source.root,
            })
            .collect();
        self.bg.send(Job::ExternalFolderTagFilter {
            library_root,
            round,
            tags: self.quiet.folder_filter.selected_tags.clone(),
            sources: job_sources,
        });
        cx.notify();
    }

    /// 去标等操作后保留当前滚动位置重跑筛选。
    pub(crate) fn rerun_quiet_folder_filter_preserve_scroll(&mut self, cx: &mut Context<Self>) {
        if !self.quiet.folder_filter.active() {
            return;
        }
        let tags = self.quiet.folder_filter.selected_tags.clone();
        if tags.is_empty() {
            return;
        }
        let scroll = self.quiet.scroll_top();
        self.start_quiet_folder_filter(tags, Some(scroll), cx);
    }

    /// 清除筛选并恢复原目录、原选中项与原滚动位置；推进轮次丢弃迟到回包。
    pub(crate) fn clear_quiet_folder_filter(&mut self, cx: &mut Context<Self>) {
        let restored = self.restore_quiet_folder_filter_view();
        if restored {
            cx.notify();
        }
    }

    fn restore_quiet_folder_filter_view(&mut self) -> bool {
        let Some(saved) = self.quiet.folder_filter.saved.take() else {
            self.quiet.folder_filter.reset();
            return false;
        };
        let scroll_y = saved.scroll_y;
        self.quiet.set_flat(saved.flat);
        self.quiet.owners = saved.owners;
        self.quiet.selection = saved.selection;
        self.quiet.anchor_rel = saved.anchor_rel;
        self.quiet.marquee = None;
        self.quiet.marquee_anchor = None;
        self.quiet.external_tags.clear();
        self.quiet.folder_filter.reset();
        self.quiet.pending_scroll_y = Some(scroll_y);
        if scroll_y.is_finite() && scroll_y > 1.0 {
            self.quiet.scroll.set_offset(point(px(0.), px(-scroll_y)));
        } else {
            self.quiet.scroll.set_offset(point(px(0.), px(0.)));
        }
        self.quiet.bump_layout();
        self.quiet.clamp_selection();
        true
    }

    /// 刷新 / 移除仓库等场景：无 cx 地恢复并清空筛选。
    pub(crate) fn cancel_quiet_folder_filter_restoring(&mut self) {
        if self.quiet.folder_filter.active() {
            self.restore_quiet_folder_filter_view();
        } else {
            self.quiet.folder_filter.reset();
        }
    }

    /// 后台筛选回包：轮次/标签/库根/来源全部校验通过才应用，过期或错误清理旧结果。
    pub(crate) fn handle_external_folder_filter_message(
        &mut self,
        msg: crate::bg::Msg,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let crate::bg::Msg::ExternalFolderTagsFiltered {
            library_root,
            round,
            tags,
            result,
        } = msg
        else {
            return;
        };
        let library_matches = self
            .lib
            .as_ref()
            .is_some_and(|lib| lib.root == library_root)
            && !self.fake_backend;
        let filter = &self.quiet.folder_filter;
        if !filter_reply_is_current(
            library_matches,
            self.quiet_folder_view_active(),
            filter.active(),
            round,
            filter.round,
            &tags,
            &filter.selected_tags,
        ) || !self.quiet_folder_filter_phase_allowed()
        {
            return;
        }
        self.quiet.folder_filter.pending = false;
        match result {
            Ok(hits) => {
                self.quiet.apply_folder_filter_hits(hits);
                cx.notify();
            }
            Err(error) => {
                // 失败不保留旧筛选结果：恢复原目录并提示。
                self.restore_quiet_folder_filter_view();
                self.show_notice(error);
                cx.notify();
            }
        }
    }

    /// 顶部筛选范围条：显示作用范围、已选标签、结果数与清除入口。
    pub(super) fn render_quiet_filter_bar(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.quiet.folder_filter.active()
            || self.is_apple_repo_active()
            || !self.quiet_folder_filter_phase_allowed()
        {
            return None;
        }
        let p = self.palette;
        let filter = &self.quiet.folder_filter;
        let pending = filter.pending;
        let applied = filter.results_applied;
        let tags = filter.selected_tags.clone();
        let count = if applied { self.quiet.flat.len() } else { 0 };
        let eagle_scope = filter.eagle_folder.clone();
        let source_count = mounted_folder_filter_sources(&self.quiet.repos).len();
        let mut bar = h_flex()
            .absolute()
            .top(px(crate::TOP_SAFE_H - 4.0))
            .left(px(crate::GRID_PAD_X))
            .right(px(crate::GRID_PAD_X))
            .h(px(30.))
            .gap(px(6.))
            .items_center()
            .overflow_hidden()
            .occlude();
        let scope_label = if let Some(scope) = &eagle_scope {
            crate::i18n::tf(
                "Eagle 文件夹 · {path} · {count} 张",
                &[("path", scope.path.clone()), ("count", format!("{count}"))],
            )
        } else if pending {
            crate::i18n::tf(
                "跨文件夹筛选 · {n} 个文件夹 · 筛选中…",
                &[("n", format!("{source_count}"))],
            )
        } else {
            crate::i18n::tf(
                "跨文件夹筛选 · {n} 个文件夹 · {count} 张",
                &[("n", format!("{source_count}")), ("count", format!("{count}"))],
            )
        };
        bar = bar.child(
            h_flex()
                .flex_shrink_0()
                .h(px(22.))
                .px(px(9.))
                .gap(px(4.))
                .rounded(px(11.))
                .bg(p.raised)
                .border_1()
                .border_color(crate::palette::alpha_mul(p.border, 0.8))
                .items_center()
                .text_size(px(11.5))
                .text_color(p.text_secondary)
                .child(icon_el(IconName::ListFilter, 11., p.accent))
                .child(scope_label),
        );
        let bar_tags: &[String] = if eagle_scope.is_some() { &[] } else { &tags };
        for tag in bar_tags {
            let name = tag.clone();
            let key = format!("qfilter:tag:{name}");
            let hover = self.hover_value(&key);
            bar = bar.child(
                condition_chip(&p, key.clone())
                    .when(pending, |d| d.opacity(0.6))
                    .child(format!("#{name}"))
                    .child(icon_el(IconName::X, 11., p.text_tertiary))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(&key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_quiet_folder_filter_tag(&name, cx);
                    })),
            );
        }
        let clear_key = "qfilter:clear";
        let clear_hover = self.hover_value(clear_key);
        bar = bar.child(
            condition_chip(&p, clear_key)
                .text_color(crate::palette::mix(p.text_secondary, p.text, clear_hover))
                .child(icon_el(IconName::X, 11., p.text_tertiary))
                .child(crate::i18n::t("清除筛选"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qfilter:clear", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.close_popup();
                    this.clear_quiet_folder_filter(cx);
                })),
        );
        Some(bar)
    }
}

/// 筛选激活时顶部安全区额外预留范围条高度。
pub(super) fn quiet_filter_top_extra(filter: &QuietFolderFilterState) -> f32 {
    if filter.active() {
        QUIET_FILTER_BAR_H
    } else {
        0.0
    }
}
