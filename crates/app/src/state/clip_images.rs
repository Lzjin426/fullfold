//! 图库「剪藏配图」派生目录、批量采纳与出处缓存状态。
//!
//! 目录只读派生自剪藏正文，不写入图库；挑图入库复用既有单张采纳的去重与出处记录。

use std::collections::{HashMap, HashSet};

use crate::api::*;
use crate::*;

/// 一条剪藏正文配图的稳定键（所属文章 + 规范化目标）。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ClipImageKey {
    pub article_id: ItemId,
    pub dest: String,
}

impl ClipImageKey {
    pub(crate) fn of(entry: &ClipImageEntry) -> Self {
        Self {
            article_id: entry.article_id.clone(),
            dest: entry.dest.clone(),
        }
    }
}

/// 剪藏配图排序方式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ClipImageSort {
    /// 按文章添加时间倒序，文内保持正文顺序。
    #[default]
    Recent,
    /// 按文章添加时间正序。
    Oldest,
    /// 按文章标题排序。
    Article,
}

impl ClipImageSort {
    pub(crate) const ALL: [ClipImageSort; 3] = [
        ClipImageSort::Recent,
        ClipImageSort::Oldest,
        ClipImageSort::Article,
    ];
    pub(crate) fn label(self) -> &'static str {
        match self {
            ClipImageSort::Recent => crate::i18n::t("最新剪藏"),
            ClipImageSort::Oldest => crate::i18n::t("最早剪藏"),
            ClipImageSort::Article => crate::i18n::t("按文章"),
        }
    }
}

/// 挑图入库后等待回包的任务上下文。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ClipAdoptContext {
    /// 剪藏配图视图里勾选一张或多张。
    Catalog,
    /// 阅读器「挑选配图」浮层。
    Picker { article_id: ItemId },
}

/// 每一页请求的条目上限（有界后台分页加载；目录本身来自派生索引）。
pub(crate) const CLIP_IMAGE_PAGE_LIMIT: usize = 120;
/// 后台补齐缺失派生缓存时每步最多读取的文章数。
pub(crate) const CLIP_IMAGE_BACKFILL_LIMIT: usize = 24;
/// 主动重试读取失败文章时每步最多重读的文章数。
pub(crate) const CLIP_IMAGE_RETRY_LIMIT: usize = 8;

/// 某一图库条目的出处解析缓存（`None` 表示请求进行中）；`seq` 防迟到旧回包覆盖新请求。
#[derive(Clone)]
pub(crate) struct SourceCacheEntry {
    pub seq: u64,
    pub result: Option<std::result::Result<Vec<ResolvedItemSource>, String>>,
    /// 发起请求时的来源快照；来源变化后旧空结果失效（None 表示旧调用未跟踪）。
    pub source_key: Option<Vec<ItemSourceRef>>,
}

/// 阅读器「挑选配图」浮层状态。
pub(crate) struct ImagePickSheet {
    pub article_id: ItemId,
    pub article_title: String,
    /// 已勾选的正文配图目标（规范化键）。
    pub selected: HashSet<String>,
}

/// 批量采纳的最终计数（以实际提交数为准；缺失的逐项结果计入失败）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BatchCounts {
    pub submitted: usize,
    pub added: usize,
    pub already: usize,
    pub trashed: usize,
    pub copy_needed: usize,
    pub failed: usize,
}

/// 挑选配图浮层的实时选择摘要；不可用项不可选也不计入。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PickSummary {
    pub selected: usize,
    pub new_count: usize,
    pub duplicate_count: usize,
    /// 图库已有同图但当前文章出处尚未记录（需显式补记，不算已入库重复项）。
    pub unlinked_count: usize,
    pub trashed_count: usize,
    pub unconfirmed_count: usize,
    pub usable_count: usize,
}

impl PickSummary {
    /// 所选全部都是已确认在库且出处已记录的图片（不新增，确认按钮改为查看已有图片）。
    pub(crate) fn all_existing(&self) -> bool {
        self.selected > 0
            && self.new_count == 0
            && self.trashed_count == 0
            && self.unconfirmed_count == 0
            && self.unlinked_count == 0
            && self.duplicate_count == self.selected
    }
}

/// 可加入图库的候选键（排除不可用配图），保持原候选顺序。
pub(crate) fn pick_usable_keys(
    dests: &[String],
    statuses: &HashMap<String, ArticleImageState>,
) -> Vec<String> {
    dests
        .iter()
        .map(|dest| crate::image_adopt::canonical_dest_key(dest))
        .filter(|key| !key.is_empty())
        .filter(|key| !matches!(statuses.get(key), Some(ArticleImageState::Unusable { .. })))
        .collect()
}

/// 当前阅读器文章里可加入图库的候选键（排除不可用配图）。
pub(crate) fn pick_usable_dests(
    adopt: &crate::image_adopt::ImageAdoptState,
) -> Vec<String> {
    pick_usable_keys(&adopt.dests, &adopt.statuses)
}

/// 计算挑选配图浮层的已选 / 新增 / 跳过重复 / 回收站 / 未确认摘要。
pub(crate) fn pick_summary(
    dests: &[String],
    statuses: &HashMap<String, ArticleImageState>,
    selected: &HashSet<String>,
) -> PickSummary {
    let usable = pick_usable_keys(dests, statuses);
    let mut summary = PickSummary {
        usable_count: usable.len(),
        ..Default::default()
    };
    let unique: HashSet<String> = usable.into_iter().collect();
    for key in unique {
        if !selected.contains(&key) {
            continue;
        }
        summary.selected += 1;
        match statuses.get(&key) {
            Some(ArticleImageState::Available) => summary.new_count += 1,
            Some(ArticleImageState::InGallery { .. }) => summary.duplicate_count += 1,
            Some(ArticleImageState::InGalleryUnlinked { .. }) => summary.unlinked_count += 1,
            Some(ArticleImageState::InTrash { .. }) => summary.trashed_count += 1,
            Some(ArticleImageState::Unusable { .. }) => {}
            None => summary.unconfirmed_count += 1,
        }
    }
    summary
}

/// 挑选配图浮层顶部的实时摘要句（按定稿明确已选、新增、跳过与未确认）。
pub(crate) fn pick_summary_copy(summary: &PickSummary) -> String {
    let mut text = crate::i18n::tf(
        "已选 {selected} 张，新增 {added} 张",
        &[
            ("selected", format!("{}", summary.selected)),
            ("added", format!("{}", summary.new_count)),
        ],
    );
    if summary.duplicate_count > 0 {
        text.push_str(&crate::i18n::tf(
            "，跳过 {duplicates} 张重复图片",
            &[("duplicates", format!("{}", summary.duplicate_count))],
        ));
    }
    if summary.unlinked_count > 0 {
        text.push_str(&crate::i18n::tf(
            "，补记 {unlinked} 张出处",
            &[("unlinked", format!("{}", summary.unlinked_count))],
        ));
    }
    if summary.trashed_count > 0 {
        text.push_str(&crate::i18n::tf(
            "，{trashed} 张在回收站",
            &[("trashed", format!("{}", summary.trashed_count))],
        ));
    }
    if summary.unconfirmed_count > 0 {
        text.push_str(&crate::i18n::tf(
            "，未确认 {unconfirmed} 张",
            &[("unconfirmed", format!("{}", summary.unconfirmed_count))],
        ));
    }
    text.push('。');
    text
}

/// 待滚到指定正文配图的文章与目标（跨后台列表回包保留）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingClipOpen {
    pub article_id: ItemId,
    pub dest: String,
}

pub(crate) struct ClipImagesState {
    /// 是否正处于图库侧栏「剪藏配图」视图。
    pub active: bool,
    pub loaded: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub catalog: ClipImageCatalog,
    /// 派生索引中的配图条目总数（分页累计时可能大于已加载条目数）。
    pub total: usize,
    /// 尚未写入派生索引、等待后台增量加载的文章数。
    pub pending_articles: usize,
    pub unreadable_articles: usize,
    /// 下一页偏移；为 `None` 表示已加载完当前索引中的全部页。
    pub next_offset: Option<usize>,
    /// 当前分页/增量加载批次序号，回包按它校验。
    pub request_id: u64,
    pub page_inflight: bool,
    pub backfill_inflight: bool,
    /// 最近一次目录请求的库代次，回包按它校验。
    pub load_gen: u64,
    pub search: Option<Entity<InputState>>,
    pub query: String,
    pub author: Option<String>,
    pub site: Option<String>,
    pub year: Option<i32>,
    pub article: Option<ItemId>,
    pub sort: ClipImageSort,
    pub selected: Vec<ClipImageKey>,
    pub anchor: Option<usize>,
    pub thumbs: HashMap<(PathBuf, u32), PathBuf>,
    pub thumb_pending: HashSet<(PathBuf, u32)>,
    pub thumb_failed: HashSet<(PathBuf, u32)>,
    /// 缩略图轮次：刷新/重载递增，迟到旧轮次回包（含失败）不得污染新状态。
    pub thumb_round: u64,
    pub batch_seq: u64,
    pub batch_inflight: Option<(u64, ClipAdoptContext)>,
    /// 实际提交的条目数：完成汇总以它为准，选中数不得和它悄悄不一致。
    pub batch_submitted: usize,
    pub last_batch: Option<AdoptBatchResult>,
    pub sources: HashMap<ItemId, SourceCacheEntry>,
    pub source_seq: u64,
    pub retry_inflight: bool,
    pub pick: Option<ImagePickSheet>,
    pub pending_open: Option<PendingClipOpen>,
    pub pending_reader_id: Option<ItemId>,
}

impl Default for ClipImagesState {
    fn default() -> Self {
        Self {
            active: false,
            loaded: false,
            loading: false,
            error: None,
            catalog: ClipImageCatalog::default(),
            total: 0,
            pending_articles: 0,
            unreadable_articles: 0,
            next_offset: None,
            request_id: 0,
            page_inflight: false,
            backfill_inflight: false,
            load_gen: 0,
            search: None,
            query: String::new(),
            author: None,
            site: None,
            year: None,
            article: None,
            sort: ClipImageSort::default(),
            selected: Vec::new(),
            anchor: None,
            thumbs: HashMap::new(),
            thumb_pending: HashSet::new(),
            thumb_failed: HashSet::new(),
            thumb_round: 0,
            batch_seq: 0,
            batch_inflight: None,
            batch_submitted: 0,
            last_batch: None,
            sources: HashMap::new(),
            source_seq: 0,
            retry_inflight: false,
            pick: None,
            pending_open: None,
            pending_reader_id: None,
        }
    }
}

impl ClipImagesState {
    /// 换库：旧库目录、缩略图、选择、出处缓存与在飞回包全部作废。
    pub(crate) fn reset_for_library(&mut self) {
        let search = self.search.clone();
        *self = Self {
            search,
            ..Default::default()
        };
    }

    pub(crate) fn leave(&mut self) {
        self.active = false;
        self.pick = None;
    }

    /// 目录是否已把当前索引全部页加载完且没有待整理文章（部分加载不得当作全部）。
    pub(crate) fn all_loaded(&self) -> bool {
        self.loaded
            && self.error.is_none()
            && !self.loading
            && !self.page_inflight
            && !self.backfill_inflight
            && self.next_offset.is_none()
            && self.pending_articles == 0
    }

    /// 开始新一轮分页加载：清空上一轮目录、选择与缩略图失败状态，保留搜索输入实体。
    ///
    /// 刷新会让上一轮选择失效并重试失败缩略图；调用方需在清空前读取 `selected.len()`
    /// 并向用户明确提示被清除的数量。旧轮次在飞回包按 `request_id` / `thumb_round` 丢弃。
    pub(crate) fn begin_reload(&mut self, library_gen: u64) {
        self.request_id = self.request_id.wrapping_add(1).max(1);
        self.loading = true;
        self.loaded = false;
        self.error = None;
        self.catalog = ClipImageCatalog::default();
        self.total = 0;
        self.pending_articles = 0;
        self.unreadable_articles = 0;
        self.next_offset = None;
        self.page_inflight = false;
        self.backfill_inflight = false;
        self.load_gen = library_gen;
        self.selected.clear();
        self.anchor = None;
        self.thumb_failed.clear();
        self.thumb_pending.clear();
        self.thumb_round = self.thumb_round.wrapping_add(1).max(1);
        self.retry_inflight = false;
    }

    /// 合并一页派生目录结果；返回本轮分页是否已到最后一页。
    pub(crate) fn merge_page(&mut self, offset: usize, page: ClipImagePage) -> bool {
        if offset == 0 {
            self.catalog.entries = page.entries;
        } else {
            for entry in page.entries {
                if let Some(existing) = self.catalog.entries.iter_mut().find(|e| {
                    e.article_id == entry.article_id && e.dest == entry.dest
                }) {
                    *existing = entry;
                } else {
                    self.catalog.entries.push(entry);
                }
            }
        }
        self.total = page.total;
        self.pending_articles = page.pending_articles;
        self.unreadable_articles = page.unreadable_articles;
        self.catalog.unreadable_articles = page.unreadable_articles;
        self.next_offset = page.next_offset;
        self.loaded = true;
        let finished = page.next_offset.is_none();
        if finished {
            self.loading = false;
        }
        finished
    }

    /// 缩略图失败状态：重载后清空失败集合即可重新请求；迟到的旧轮次回包被丢弃。
    pub(crate) fn apply_thumb_result(
        &mut self,
        round: u64,
        key: (PathBuf, u32),
        result: Option<PathBuf>,
    ) -> bool {
        if round != self.thumb_round {
            return false;
        }
        self.thumb_pending.remove(&key);
        match result {
            Some(path) => {
                self.thumb_failed.remove(&key);
                self.thumbs.insert(key, path);
            }
            None => {
                self.thumb_failed.insert(key);
            }
        }
        true
    }

    /// 开启一次出处请求：返回递增序号并写入占位；旧序号回包不得覆盖。
    pub(crate) fn begin_source_request(&mut self, item_id: &ItemId) -> u64 {
        self.source_seq = self.source_seq.wrapping_add(1).max(1);
        let seq = self.source_seq;
        self.sources.insert(
            item_id.clone(),
            SourceCacheEntry {
                seq,
                result: None,
                source_key: None,
            },
        );
        seq
    }

    /// 应用出处回包：仅当前缓存项且序号匹配时生效（防迟到乱序覆盖）。
    pub(crate) fn apply_source_result(
        &mut self,
        item_id: &ItemId,
        seq: u64,
        result: std::result::Result<Vec<ResolvedItemSource>, String>,
    ) -> bool {
        let Some(entry) = self.sources.get_mut(item_id) else {
            return false;
        };
        if entry.seq != seq {
            return false;
        }
        entry.result = Some(result);
        true
    }

    /// 站点显示名（用于按网站筛选与展示）。
    pub(crate) fn site_of(entry: &ClipImageEntry) -> Option<String> {
        crate::site_name(entry.source_url.as_deref())
            .filter(|name| !name.trim().is_empty())
    }

    /// 剪藏年份（按添加时间本地时区）；不合法时为 None。
    pub(crate) fn year_of(entry: &ClipImageEntry) -> Option<i32> {
        use chrono::{Datelike, Local, TimeZone};
        Local
            .timestamp_millis_opt(entry.added_at)
            .single()
            .map(|dt| dt.year())
    }

    fn matches_query(entry: &ClipImageEntry, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        let site = Self::site_of(entry).unwrap_or_default();
        entry.article_title.to_lowercase().contains(&q)
            || entry
                .author
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .contains(&q)
            || site.to_lowercase().contains(&q)
            || entry
                .source_url
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .contains(&q)
            || entry.dest.to_lowercase().contains(&q)
    }

    /// 当前筛选与排序后的配图条目（返回副本，避免渲染期借用冲突）。
    pub(crate) fn visible_entries(&self) -> Vec<ClipImageEntry> {
        let mut out: Vec<ClipImageEntry> = self
            .catalog
            .entries
            .iter()
            .filter(|entry| Self::matches_query(entry, &self.query))
            .filter(|entry| {
                self.author
                    .as_deref()
                    .is_none_or(|a| entry.author.as_deref() == Some(a))
            })
            .filter(|entry| {
                self.site
                    .as_deref()
                    .is_none_or(|s| Self::site_of(entry).as_deref() == Some(s))
            })
            .filter(|entry| {
                self.year
                    .is_none_or(|y| Self::year_of(entry) == Some(y))
            })
            .filter(|entry| {
                self.article
                    .as_ref()
                    .is_none_or(|id| &entry.article_id == id)
            })
            .cloned()
            .collect();
        match self.sort {
            ClipImageSort::Recent => {
                out.sort_by(|a, b| b.added_at.cmp(&a.added_at).then(a.index.cmp(&b.index)));
            }
            ClipImageSort::Oldest => {
                out.sort_by(|a, b| a.added_at.cmp(&b.added_at).then(a.index.cmp(&b.index)));
            }
            ClipImageSort::Article => {
                out.sort_by(|a, b| {
                    a.article_title
                        .to_lowercase()
                        .cmp(&b.article_title.to_lowercase())
                        .then(a.index.cmp(&b.index))
                });
            }
        }
        out
    }

    pub(crate) fn authors(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .catalog
            .entries
            .iter()
            .filter_map(|e| e.author.clone())
            .filter(|a| !a.trim().is_empty())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    pub(crate) fn sites(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .catalog
            .entries
            .iter()
            .filter_map(Self::site_of)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    pub(crate) fn years(&self) -> Vec<i32> {
        let mut out: Vec<i32> = self
            .catalog
            .entries
            .iter()
            .filter_map(Self::year_of)
            .collect();
        out.sort_unstable_by(|a, b| b.cmp(a));
        out.dedup();
        out
    }

    pub(crate) fn articles(&self) -> Vec<(ItemId, String)> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for entry in &self.catalog.entries {
            if seen.insert(entry.article_id.clone()) {
                out.push((entry.article_id.clone(), entry.article_title.clone()));
            }
        }
        out
    }

    /// 已入库（非回收站）的配图数量。
    pub(crate) fn in_gallery_count(&self) -> usize {
        self.catalog
            .entries
            .iter()
            .filter(|e| e.gallery_id.is_some() && !e.gallery_trashed)
            .count()
    }

    /// 回收站里的已入库配图数量。
    pub(crate) fn trashed_count(&self) -> usize {
        self.catalog
            .entries
            .iter()
            .filter(|e| e.gallery_id.is_some() && e.gallery_trashed)
            .count()
    }

    /// 旧条目仅元数据吻合、尚不能确认是否已入库的配图数量。
    pub(crate) fn unconfirmed_count(&self) -> usize {
        self.catalog
            .entries
            .iter()
            .filter(|e| e.gallery_id.is_none() && e.gallery_unconfirmed)
            .count()
    }

    pub(crate) fn article_count(&self) -> usize {
        self.catalog
            .entries
            .iter()
            .map(|e| &e.article_id)
            .collect::<HashSet<_>>()
            .len()
    }

    pub(crate) fn is_selected(&self, key: &ClipImageKey) -> bool {
        self.selected.iter().any(|k| k == key)
    }

    pub(crate) fn toggle_selected(&mut self, key: ClipImageKey, visible: &[ClipImageEntry]) {
        let Some(ix) = visible.iter().position(|e| ClipImageKey::of(e) == key) else {
            return;
        };
        if visible[ix].unavailable.is_some() {
            return;
        }
        if let Some(pos) = self.selected.iter().position(|k| k == &key) {
            self.selected.remove(pos);
        } else {
            self.selected.push(key);
        }
        self.anchor = Some(ix);
    }

    /// 单选当前可见条目；不可用或不存在时不改选择。
    pub(crate) fn select_single_visible(
        &mut self,
        ix: usize,
        visible: &[ClipImageEntry],
    ) -> bool {
        let Some(entry) = visible.get(ix) else {
            return false;
        };
        if entry.unavailable.is_some() {
            return false;
        }
        self.selected = vec![ClipImageKey::of(entry)];
        self.anchor = Some(ix);
        true
    }

    /// Shift 连选：目标不可用时不修改选择；范围中的不可用项一律跳过。
    pub(crate) fn select_range_visible(
        &mut self,
        anchor: Option<usize>,
        target_ix: usize,
        visible: &[ClipImageEntry],
    ) -> bool {
        let Some(target) = visible.get(target_ix) else {
            return false;
        };
        if target.unavailable.is_some() {
            return false;
        }
        let anchor = anchor.unwrap_or(target_ix).min(visible.len() - 1);
        let (lo, hi) = if anchor <= target_ix {
            (anchor, target_ix)
        } else {
            (target_ix, anchor)
        };
        self.selected = visible[lo..=hi]
            .iter()
            .filter(|e| e.unavailable.is_none())
            .map(ClipImageKey::of)
            .collect();
        self.anchor = Some(target_ix);
        true
    }

    pub(crate) fn select_all_visible(&mut self, visible: &[ClipImageEntry]) {
        self.selected = visible
            .iter()
            .filter(|e| e.unavailable.is_none())
            .map(ClipImageKey::of)
            .collect();
        self.anchor = None;
    }

    /// 筛选/搜索切换后清除不再可见或不可用的选择，返回清除数量（调用方明确提示）。
    pub(crate) fn retain_selection_visible(&mut self, visible: &[ClipImageEntry]) -> usize {
        let allowed: HashSet<ClipImageKey> = visible
            .iter()
            .filter(|e| e.unavailable.is_none())
            .map(ClipImageKey::of)
            .collect();
        let before = self.selected.len();
        self.selected.retain(|key| allowed.contains(key));
        let removed = before - self.selected.len();
        if removed > 0 {
            self.anchor = None;
        }
        removed
    }

    pub(crate) fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    /// 按批量采纳结果更新本地目录中的入库状态；返回 `(新增, 已在库, 回收站, 不可硬链, 失败)`。
    pub(crate) fn apply_batch_result(&mut self, result: &AdoptBatchResult) -> (usize, usize, usize, usize, usize) {
        let mut added = 0usize;
        let mut already = 0usize;
        let mut trashed = 0usize;
        let mut copy_needed = 0usize;
        let mut failed = 0usize;
        for item in &result.items {
            let entry = self
                .catalog
                .entries
                .iter_mut()
                .find(|e| e.article_id == item.article_id && e.dest == item.dest);
            match &item.outcome {
                Ok(AdoptImageOutcome::Added { id }) => {
                    added += 1;
                    if let Some(entry) = entry {
                        entry.gallery_id = Some(id.clone());
                        entry.gallery_trashed = false;
                        entry.gallery_unconfirmed = false;
                    }
                }
                Ok(AdoptImageOutcome::AlreadyInGallery { id }) => {
                    already += 1;
                    if let Some(entry) = entry {
                        entry.gallery_id = Some(id.clone());
                        entry.gallery_trashed = false;
                        entry.gallery_unconfirmed = false;
                    }
                }
                Ok(AdoptImageOutcome::InTrash { id }) => {
                    trashed += 1;
                    if let Some(entry) = entry {
                        entry.gallery_id = Some(id.clone());
                        entry.gallery_trashed = true;
                        entry.gallery_unconfirmed = false;
                    }
                }
                Ok(AdoptImageOutcome::LinkUnsupported { .. }) => {
                    copy_needed += 1;
                }
                Err(_) => {
                    failed += 1;
                }
            }
        }
        (added, already, trashed, copy_needed, failed)
    }

    /// 按实际提交数汇总批量结果；核心少返回的条目如实计入失败，绝不悄悄吞掉。
    pub(crate) fn apply_batch_result_submitted(
        &mut self,
        submitted: usize,
        result: &AdoptBatchResult,
    ) -> BatchCounts {
        let (added, already, trashed, copy_needed, failed_items) =
            self.apply_batch_result(result);
        let missing = submitted.saturating_sub(result.items.len());
        BatchCounts {
            submitted,
            added,
            already,
            trashed,
            copy_needed,
            failed: failed_items + missing,
        }
    }
}

/// 批量采纳结果的一句话汇总（纯函数，界面与测试共用）；始终如实列出新增、重复、失败数。
pub(crate) fn batch_summary_copy(counts: &BatchCounts) -> String {
    let mut parts = vec![crate::i18n::tf(
        "已选 {selected} 张：新增 {added} 张，重复 {already} 张，失败 {failed} 张",
        &[
            ("selected", format!("{}", counts.submitted)),
            ("added", format!("{}", counts.added)),
            ("already", format!("{}", counts.already)),
            ("failed", format!("{}", counts.failed)),
        ],
    )];
    if counts.trashed > 0 {
        parts.push(crate::i18n::tf(
            "{trashed} 张已在回收站",
            &[("trashed", format!("{}", counts.trashed))],
        ));
    }
    if counts.copy_needed > 0 {
        parts.push(crate::i18n::tf(
            "{copy_needed} 张暂不支持硬链接，请单张查看后选择保存副本",
            &[("copy_needed", format!("{}", counts.copy_needed))],
        ));
    }
    parts.join("；")
}

#[cfg(test)]
#[path = "../../tests/unit/clip_images_tests.rs"]
mod tests;
