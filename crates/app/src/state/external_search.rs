//! 外部图片搜索结果（本机文件夹 / Quiet / Obsidian / Eagle）界面状态与条目映射。

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_search::ExternalSearchHit;

use crate::api::{ExternalItemOrigin, ItemKind, ItemSourceKind, ItemSummary, TagCount};

/// 外部图片搜索结果状态；同一查询可先收到已有索引首批，再收到同步后的更新。
#[derive(Default)]
pub(crate) struct ExternalSearchState {
    /// 当前查询是否启用外部来源（点图库标签或搜索时启用）。
    pub(crate) active: bool,
    /// 当前结果对应的查询代次与轮次；迟到回包严格丢弃。
    pub(crate) generation: u64,
    pub(crate) round: u64,
    pub(crate) pending: bool,
    /// 当前轮命中的外部条目（已转换为列表摘要，带来源定位）。
    pub(crate) items: Rc<Vec<ItemSummary>>,
    /// 当前轮命中总数（优先采用 `ExternalSearchPage.total`，不把已加载条数当总数）。
    pub(crate) total: usize,
    /// 命中列表是否被页上限截断，或过滤后计数无法确认（界面明确显示截断）。
    pub(crate) truncated: bool,
    /// 本会话已同步过索引的仓库 id；进入仓库重扫 / 添加移除仓库时失效。
    pub(crate) synced_repos: HashSet<String>,
    /// 已随在途外部查询请求同步、尚未回报完成的仓库 id；避免连续输入时重复排队全量扫描。
    pub(crate) sync_inflight: HashSet<String>,
    /// Ctrl+K 搜索面板外部查询代次（面板开关/查询变化递增，迟到回包丢弃）。
    pub(crate) panel_generation: u64,
}

impl ExternalSearchState {
    /// 切库：清空全部外部结果与会话同步记录（索引文件本身按库隔离）。
    pub(crate) fn reset_for_library(&mut self) {
        self.active = false;
        self.generation = 0;
        self.round = self.round.wrapping_add(1);
        self.pending = false;
        self.items = Rc::new(Vec::new());
        self.total = 0;
        self.truncated = false;
        self.synced_repos.clear();
        self.sync_inflight.clear();
        self.panel_generation = self.panel_generation.wrapping_add(1);
    }

    /// 开始一次新的查询轮次（无论是否启用外部搜索都推进，旧回包作废）。
    pub(crate) fn begin_round(&mut self, generation: u64, active: bool) -> u64 {
        self.generation = generation;
        self.round = self.round.wrapping_add(1);
        self.active = active;
        self.pending = active;
        self.items = Rc::new(Vec::new());
        self.total = 0;
        self.truncated = false;
        self.round
    }
}

/// 选出本次要请求后台按需同步的仓库候选 id（纯内存判断，不探测文件系统）。
///
/// 可用性由后台 `collect_active_external_sources` 判断；已在途的仓库不重复排队，
/// 避免连续输入时重复全库扫描。
pub(crate) fn pending_sync_repo_ids(
    repos: &[crate::bg::ExternalSearchRepo],
    synced: &HashSet<String>,
    inflight: &HashSet<String>,
) -> Vec<String> {
    repos
        .iter()
        .filter(|repo| {
            // Eagle 走按需内存目录，不写入/不依赖磁盘外部搜索索引，因此不排队同步。
            repo.kind != ExternalRepoKind::Eagle
                && !synced.contains(&repo.repo_id)
                && !inflight.contains(&repo.repo_id)
        })
        .map(|repo| repo.repo_id.clone())
        .collect()
}

/// 路径是否属于已挂载的 Eagle 仓库（按仓库 id 规范化比较，避免非规范路径漏判）。
///
/// 用于选中导入时排除 Eagle 只读来源标签：绝不把来源标签写入 Fullfold 本地标签关联。
pub(crate) fn root_is_eagle_repo(
    repos: &[crate::ui::quiet_gallery_view::QuietRepo],
    root: &std::path::Path,
) -> bool {
    let id = crate::ui::quiet_gallery_view::quiet_repo_id(&root.to_string_lossy());
    repos
        .iter()
        .any(|repo| repo.kind == ExternalRepoKind::Eagle && repo.id == id)
}

/// 选中导入时的外部标签核对上下文：排除 Eagle 只读来源，绝不把来源标签写成 Fullfold 本地标签。
pub(crate) fn external_import_tags(
    library_root: &std::path::Path,
    repos: &[crate::ui::quiet_gallery_view::QuietRepo],
    entries: &[(std::path::PathBuf, std::path::PathBuf, String)],
) -> Option<crate::bg::ExternalImportTags> {
    let entries: Vec<_> = entries
        .iter()
        .filter(|(_, root, _)| !root_is_eagle_repo(repos, root))
        .map(|(path, root, rel)| crate::bg::ExternalImportTagEntry {
            path: path.clone(),
            root: root.clone(),
            rel: rel.clone(),
        })
        .collect();
    (!entries.is_empty()).then(|| crate::bg::ExternalImportTags {
        library_root: library_root.to_path_buf(),
        entries,
    })
}

/// 外部搜索结果打开时是否应被缓存离线标记拦截：Eagle 按需加载且不参与索引同步，
/// 搜索命中即允许进入仓库由真实扫描复核/恢复可用性。
pub(crate) fn external_repo_blocks_open(kind: ExternalRepoKind, available: bool) -> bool {
    !available && kind != ExternalRepoKind::Eagle
}

/// 同一规范化路径是否已被其他类型来源挂载：返回已挂载类型（不静默复用错误来源）。
pub(crate) fn repo_path_kind_conflict(
    repos: &[crate::ui::quiet_gallery_view::QuietRepo],
    kind: ExternalRepoKind,
    path: &str,
) -> Option<ExternalRepoKind> {
    let id = crate::ui::quiet_gallery_view::quiet_repo_id(path);
    repos
        .iter()
        .find(|repo| repo.id == id && repo.kind != kind)
        .map(|repo| repo.kind)
}

/// 供界面展示的外部来源类型名称。
pub(crate) fn repo_kind_label(kind: ExternalRepoKind) -> String {
    match kind {
        ExternalRepoKind::Quiet => crate::i18n::t("Quiet 仓库").to_string(),
        ExternalRepoKind::Obsidian => crate::i18n::t("Obsidian 仓库").to_string(),
        ExternalRepoKind::Folder => crate::i18n::t("本机文件夹").to_string(),
        ExternalRepoKind::Logseq => crate::i18n::t("Logseq 素材库").to_string(),
        ExternalRepoKind::SiYuan => crate::i18n::t("思源笔记素材").to_string(),
        ExternalRepoKind::Screenshots => crate::i18n::t("截图目录").to_string(),
        ExternalRepoKind::Telegram => crate::i18n::t("Telegram 已另存").to_string(),
        ExternalRepoKind::ApplePhotos => crate::i18n::t("iCloud 照片").to_string(),
        ExternalRepoKind::Eagle => crate::i18n::t("Eagle 图库").to_string(),
    }
}

/// 组装选中导入的 Eagle 校验条目（排除非 Eagle 来源；不读盘）。
pub(crate) fn external_import_eagle_checks(
    repos: &[crate::ui::quiet_gallery_view::QuietRepo],
    entries: &[(std::path::PathBuf, std::path::PathBuf, String)],
) -> Vec<crate::bg::EagleOriginalCheck> {
    entries
        .iter()
        .filter(|(_, root, _)| root_is_eagle_repo(repos, root))
        .map(|(path, root, rel)| crate::bg::EagleOriginalCheck {
            path: path.clone(),
            root: root.clone(),
            rel: rel.clone(),
        })
        .collect()
}

/// 最终读取点原图校验：Eagle 走核心 `EagleLibrary::validate_original_rel` 复核当前可见性
/// 与合法普通主文件（缺失/符号链接/越界/缩略图路径均失败）；其他来源保持既有路径语义。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn validate_quiet_original(
    kind: ExternalRepoKind,
    root: &std::path::Path,
    rel: &str,
    fallback: std::path::PathBuf,
) -> std::result::Result<std::path::PathBuf, String> {
    if kind != ExternalRepoKind::Eagle {
        return Ok(fallback);
    }
    let library = fullfold_core::eagle_library::EagleLibrary::open(root)
        .map_err(|error| error.to_string())?;
    library
        .validate_original_rel(rel)
        .map_err(|error| error.to_string())
}

#[cfg(target_family = "wasm")]
pub(crate) fn validate_quiet_original(
    _kind: ExternalRepoKind,
    _root: &std::path::Path,
    _rel: &str,
    fallback: std::path::PathBuf,
) -> std::result::Result<std::path::PathBuf, String> {
    Ok(fallback)
}

/// 外部仓库是否支持把 Fullfold 本地标签写回外部标签关联（仅 Folder / Quiet / Obsidian）。
///
/// Eagle 有自己只读的来源标签，不参与本地标签编辑或 external-tags.json。
pub(crate) fn repo_kind_supports_local_tags(kind: ExternalRepoKind) -> bool {
    matches!(
        kind,
        ExternalRepoKind::Folder | ExternalRepoKind::Quiet | ExternalRepoKind::Obsidian
    )
}

/// 由 `ExternalSearchPage.total` 与已加载命中数得出界面总数与截断标记。
///
/// - `page.total` 是满足查询条件的真实总数（索引计数，不受页上限影响）；
/// - `truncated = page.total > loaded`：命中列表只加载了前若干条，但总数真实；
/// - 若计数反而小于实际命中（过滤后无法确认完整总数），绝不冒充精确总数，
///   以已加载数为下界并标记截断（`total <= loaded` 时界面显示 `N+`）。
pub(crate) fn resolve_external_total(page_total: usize, loaded: usize) -> (usize, bool) {
    if page_total < loaded {
        (loaded, true)
    } else {
        (page_total, page_total > loaded)
    }
}

impl ExternalSearchState {
    /// 总数是否只是无法确认上限时的下界（此时界面必须明确显示截断）。
    pub(crate) fn total_is_lower_bound(&self) -> bool {
        self.truncated && self.total <= self.items.len()
    }
}

/// 按空间选择界面标签口径：图库空间合并外部已验证计数，剪藏空间只用内部原始计数。
pub(crate) fn tags_for_space(
    gallery: bool,
    base: &[TagCount],
    external: &HashMap<String, usize>,
) -> Vec<TagCount> {
    if gallery {
        merge_tag_counts(base, external)
    } else {
        base.to_vec()
    }
}

/// 合并筛选芯片标签与侧栏标签导航（`NavSel::Tag`）得到本次外部查询的标签条件。
pub(crate) fn merge_external_query_tags(tags: &[String], nav_tag: Option<&str>) -> Vec<String> {
    let mut out = tags.to_vec();
    if let Some(tag) = nav_tag {
        if !out.iter().any(|existing| existing == tag) {
            out.push(tag.to_string());
        }
    }
    out
}

/// 仓库类型 → 来源类型；Apple 照片不参与外部标签/索引，返回 `None`。
pub(crate) fn source_kind_for_repo(kind: ExternalRepoKind) -> Option<ItemSourceKind> {
    match kind {
        ExternalRepoKind::Folder
        | ExternalRepoKind::Logseq
        | ExternalRepoKind::SiYuan
        | ExternalRepoKind::Screenshots
        | ExternalRepoKind::Telegram => Some(ItemSourceKind::Folder),
        ExternalRepoKind::Quiet => Some(ItemSourceKind::Quiet),
        ExternalRepoKind::Obsidian => Some(ItemSourceKind::Obsidian),
        ExternalRepoKind::Eagle => Some(ItemSourceKind::Eagle),
        ExternalRepoKind::ApplePhotos => None,
    }
}

/// 来源类型的界面标签（来源角标与来源过滤共用）。
pub(crate) fn source_label(kind: ItemSourceKind) -> String {
    match kind {
        ItemSourceKind::Internal => crate::i18n::t("内部图库").to_string(),
        ItemSourceKind::Folder => crate::i18n::t("本机文件夹").to_string(),
        ItemSourceKind::Quiet => "Quiet".to_string(),
        ItemSourceKind::Obsidian => "Obsidian".to_string(),
        ItemSourceKind::Eagle => "Eagle".to_string(),
    }
}

/// 外部搜索命中 → 主列表摘要（ID 带 `ext:` 前缀，绝不与内部条目 ID 混淆）。
pub(crate) fn summary_from_hit(hit: ExternalSearchHit) -> Option<ItemSummary> {
    let source = source_kind_for_repo(hit.kind)?;
    let id = format!("ext:{}:{}", hit.source_id, hit.rel);
    Some(ItemSummary {
        id,
        title: hit.title,
        kind: ItemKind::Image,
        ext: hit.ext,
        width: hit.width,
        height: hit.height,
        bytes: hit.bytes,
        added_at: hit.mtime_ms,
        favorite: false,
        tags: hit.tags,
        palette: Vec::new(),
        source_url: None,
        author: None,
        excerpt: None,
        reading_min: 0,
        duration_ms: 0,
        expected_bytes: None,
        read: true,
        highlight_count: 0,
        has_cover: false,
        platform: None,
        video_ready: false,
        site_icon: None,
        rating: 0,
        is_live_photo: false,
        live_photo_video: None,
        origin: Some(ExternalItemOrigin {
            source,
            repo_id: hit.repo_id,
            repo_name: hit.repo_name,
            source_id: hit.source_id,
            root: hit.root,
            rel: hit.rel,
            folder: hit.folder,
        }),
    })
}

/// 合并内部基线与外部结果为最终列表与总数（纯函数，数量严格等于展示条数之和）。
///
/// - 默认「全部图片」（无标签/搜索）不会传入外部结果，仍只看内部；
/// - 点标签或搜索时四来源可同时展示，来源过滤芯片决定是否包含内部 / 外部；
/// - 剪藏空间始终只展示内部列表。
pub(crate) fn merge_items(
    base: &[ItemSummary],
    base_total: usize,
    external: &[ItemSummary],
    external_total: usize,
    sources: &[ItemSourceKind],
    external_active: bool,
    gallery: bool,
) -> (Vec<ItemSummary>, usize) {
    let internal_allowed =
        !gallery || sources.is_empty() || sources.contains(&ItemSourceKind::Internal);
    let external_allowed = gallery
        && external_active
        && (sources.is_empty()
            || sources.iter().any(|source| *source != ItemSourceKind::Internal));
    let mut items = Vec::new();
    if internal_allowed {
        items.extend(base.iter().cloned());
    }
    let internal_total = if internal_allowed { base_total } else { 0 };
    let mut shown_external_total = 0;
    if external_allowed {
        items.extend(external.iter().cloned());
        // 总数用页面真实总数（不把页上限内的加载条数当总数）；异常时至少不低于已加载数。
        shown_external_total = external_total.max(external.len());
    }
    (items, internal_total.saturating_add(shown_external_total))
}

/// 条目是否外部搜索结果（外部条目只读，不得进入内部删除/改写等操作）。
pub(crate) fn is_external_item(item: &ItemSummary) -> bool {
    item.origin.is_some()
}

/// 外部条目 ID 前缀：任何仍可能被当成内部 ID 传递的入口都用它拒绝。
pub(crate) fn is_external_item_id(id: &str) -> bool {
    id.starts_with("ext:")
}

/// 外部条目的来源角标文案（来源类型 + 仓库名，界面明确来源用）。
pub(crate) fn source_badge(origin: &ExternalItemOrigin) -> String {
    format!("{} · {}", source_label(origin.source), origin.repo_name)
}

/// 应用一条外部缩略图回包：仅当代际一致且该 (id, px) 仍在途时写入缓存或负缓存，
/// 避免清缓存后旧队列任务把已删路径写回内存缓存或留下失败的可见残留。
pub(crate) fn apply_external_thumb_result(
    thumbs: &mut crate::state::thumb_cache::ThumbCache,
    id: String,
    px: u32,
    generation: u64,
    path: std::result::Result<std::path::PathBuf, String>,
) -> bool {
    if !thumbs.accept_result(&id, px, generation) {
        return false;
    }
    match path {
        Ok(path) => thumbs.insert(id, px, path),
        Err(_) => thumbs.mark_failed(&id, px),
    }
    true
}

#[cfg(test)]
#[path = "../../tests/unit/external_search_tests.rs"]
mod tests;

/// 选中项是否为外部只读搜索结果（仅单选时返回其摘要）。
pub(crate) fn selected_external_item<'a>(
    items: &'a [ItemSummary],
    selection: &[String],
) -> Option<&'a ItemSummary> {
    if selection.len() != 1 {
        return None;
    }
    items
        .iter()
        .find(|item| item.id == selection[0] && item.origin.is_some())
}

/// 选区中是否含外部只读条目（用于拦截内部修改/删除等操作）。
pub(crate) fn selection_has_external_ids(selection: &[String]) -> bool {
    selection.iter().any(|id| is_external_item_id(id))
}

/// 合并内部标签计数与外部已验证标签计数（不按当前来源过滤，保留统一标签总数语义）。
///
/// 内部计数来自主库 `tags_for`，外部计数来自外部搜索索引按活跃来源聚合；
/// 同标签相加，排序与主库一致（计数降序、名称升序）。
pub(crate) fn merge_tag_counts(
    base: &[TagCount],
    external: &HashMap<String, usize>,
) -> Vec<TagCount> {
    let mut out: Vec<TagCount> = base.to_vec();
    for (name, count) in external {
        if *count == 0 {
            continue;
        }
        if let Some(existing) = out.iter_mut().find(|tc| tc.name.eq_ignore_ascii_case(name)) {
            existing.count = existing.count.saturating_add(*count);
        } else {
            out.push(TagCount {
                name: name.clone(),
                count: *count,
                icon: None,
                color: None,
            });
        }
    }
    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    out
}
