//! Eagle 图库只读内存目录：显式加载/刷新、按需搜索映射与失效清理。
//!
//! 硬边界：只在内存里缓存 `EagleCatalog`，不写磁盘索引/缓存，不启动 Eagle、不联网；
//! 搜索输入命中缓存时不重扫；首次按需加载一次；用户显式刷新或失效/卸载/切库才更新/清理。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::*;
use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::eagle_library::{
    asset_rel, EagleAsset, EagleCatalog, EagleLibrary, EagleLoadProgress, EagleSearchQuery,
};
use fullfold_core::external_search::{
    ExternalSearchHit, ExternalSearchPage, ExternalSearchQuery,
};
use fullfold_core::external_tags::source_id_for_root;
use fullfold_core::quiet_gallery::{QuietGallery, ScanPhase, ScanProgress};

/// Eagle 库根是否可用（只做目录/文件元数据探测，不读元数据内容、不扫描素材）。
pub(crate) fn eagle_root_available(root: &Path) -> bool {
    root.is_dir()
        && std::fs::symlink_metadata(
            root.join(fullfold_core::eagle_library::EAGLE_METADATA_FILE),
        )
        .is_ok_and(|meta| meta.is_file())
        && std::fs::symlink_metadata(
            root.join(fullfold_core::eagle_library::EAGLE_IMAGES_DIR),
        )
        .is_ok_and(|meta| meta.is_dir())
}

struct EagleEntry {
    /// 所属 Fullfold 图库根：切库后旧缓存绝不跨库复用。
    library_root: PathBuf,
    /// 配置的 Eagle 仓库根路径（与浏览/搜索相对路径前缀一致）。
    repo_root: PathBuf,
    catalog: EagleCatalog,
    gallery: QuietGallery,
    /// 可见文件夹层次与素材归属（受保护子树已由核心剔除）。
    folder_nav: EagleFolderNav,
    scan_ms: u64,
}

/// 按仓库 id 隔离的 Eagle 只读内存目录缓存（单后台线程独占访问）。
#[derive(Default)]
pub(super) struct EagleCache {
    entries: HashMap<String, EagleEntry>,
}

impl EagleCache {
    /// 切库 / 关闭时清空全部 Eagle 内存目录。
    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }

    /// 卸载单个仓库：丢弃其内存目录，不触碰 Eagle 库文件。
    pub(super) fn drop_repo(&mut self, repo_id: &str) {
        self.entries.remove(repo_id);
    }

    /// 仅保留当前库、当前已挂载 Eagle 仓库的缓存，隔离撤挂/改路径/切库残留。
    fn prune(&mut self, library_root: &Path, repos: &[ExternalSearchRepo]) {
        let mounted: HashSet<&str> = repos
            .iter()
            .filter(|repo| repo.kind == ExternalRepoKind::Eagle)
            .map(|repo| repo.repo_id.as_str())
            .collect();
        self.entries.retain(|repo_id, entry| {
            mounted.contains(repo_id.as_str())
                && entry.library_root == library_root
                && entry.repo_root.as_path() == repos.iter().find(|r| &r.repo_id == repo_id).map(|r| r.repo_root.as_path()).unwrap_or(Path::new(""))
        });
    }

    /// 仅对来自已挂载 Eagle 仓库的缩略图源路径做最终读取校验：
    /// 返回 `None` 表示非 Eagle 路径；`Some(Ok)` 是实时校验后的合法主文件路径，
    /// `Some(Err)` 拒绝缺失/受保护/符号链接/越界/缩略图路径。不扫描、不写盘。
    pub(super) fn validate_thumb_source(
        &self,
        source: &Path,
    ) -> Option<std::result::Result<PathBuf, String>> {
        let (root, rel) = self.entries.values().find_map(|entry| {
            let canonical = &entry.catalog.info().root;
            let rel_path = source
                .strip_prefix(&entry.repo_root)
                .or_else(|_| source.strip_prefix(canonical))
                .ok()?;
            let rel = rel_path.to_str()?.replace('\\', "/");
            rel.starts_with("images/")
                .then(|| (entry.repo_root.clone(), rel))
        })?;
        Some(
            EagleLibrary::open(&root)
                .and_then(|library| library.validate_original_rel(&rel))
                .map_err(err),
        )
    }

    /// 取缓存；缺失/换库/换路径时按需加载一次（之后同一会话输入直接命中内存）。
    fn ensure_loaded(
        &mut self,
        library_root: &Path,
        repo: &ExternalSearchRepo,
    ) -> std::result::Result<(), String> {
        if !eagle_root_available(&repo.repo_root) {
            self.entries.remove(&repo.repo_id);
            return Err(crate::i18n::t("Eagle 图库离线或不可用").to_string());
        }
        let valid = self.entries.get(&repo.repo_id).is_some_and(|entry| {
            entry.library_root == library_root && entry.repo_root == repo.repo_root
        });
        if !valid {
            self.entries.remove(&repo.repo_id);
            let entry = load_eagle_entry(
                library_root.to_path_buf(),
                repo.repo_root.clone(),
                None,
                None,
            )
            .map_err(err)?;
            self.entries.insert(repo.repo_id.clone(), entry);
        }
        Ok(())
    }
}

fn folder_node_view(node: &fullfold_core::eagle_library::EagleFolderNode) -> EagleFolderNode {
    EagleFolderNode {
        id: node.id.clone(),
        name: node.name.clone(),
        path: node.path.clone(),
        children: node.children.iter().map(folder_node_view).collect(),
    }
}

/// 从内存目录构造 UI 可见文件夹树与素材归属；再次过滤仅保留可见树中的文件夹 ID。
pub(super) fn eagle_folder_nav(catalog: &EagleCatalog) -> EagleFolderNav {
    let tree: Vec<EagleFolderNode> = catalog.folders().iter().map(folder_node_view).collect();
    fn collect_ids(node: &EagleFolderNode, out: &mut HashSet<String>) {
        out.insert(node.id.clone());
        for child in &node.children {
            collect_ids(child, out);
        }
    }
    let mut visible = HashSet::new();
    for node in &tree {
        collect_ids(node, &mut visible);
    }
    let mut by_rel = HashMap::new();
    for asset in catalog.assets() {
        let ids: Vec<String> = asset
            .folder_ids
            .iter()
            .filter(|id| visible.contains(*id))
            .cloned()
            .collect();
        if !ids.is_empty() {
            by_rel.insert(fullfold_core::eagle_library::asset_rel(asset), ids);
        }
    }
    EagleFolderNav { tree, by_rel }
}

fn load_eagle_entry(
    library_root: PathBuf,
    repo_root: PathBuf,
    cancel: Option<&AtomicBool>,
    mut report: Option<&mut dyn FnMut(&EagleLoadProgress) -> bool>,
) -> std::result::Result<EagleEntry, CoreError> {
    let started = Instant::now();
    let library = EagleLibrary::open(&repo_root)?;
    let catalog = if let Some(callback) = report.as_deref_mut() {
        library.load_catalog_with_progress(callback)?
    } else {
        library.load_catalog()?
    };
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(CoreError::Canceled);
    }
    let gallery = catalog.browse_gallery();
    let folder_nav = eagle_folder_nav(&catalog);
    Ok(EagleEntry {
        library_root,
        repo_root,
        catalog,
        gallery,
        folder_nav,
        scan_ms: started.elapsed().as_millis() as u64,
    })
}

impl Worker {
    /// 普通文件缩略图：Eagle 路径在最终读取前复用核心校验，拒绝缺失/受保护/符号链接/越界路径。
    pub(super) fn run_quiet_thumb(&self, job: Job) {
        let Job::QuietThumb {
            source,
            px,
            generation,
            ..
        } = job
        else {
            return;
        };
        let result = match self.eagle.validate_thumb_source(&source) {
            Some(Err(message)) => Err(message),
            checked => {
                let target = checked
                    .and_then(|item| item.ok())
                    .unwrap_or_else(|| source.clone());
                match self.backend.as_ref() {
                    Some(backend) => backend.quiet_thumbnail(&target, px).map_err(err),
                    None => Err(crate::i18n::t("尚未打开图库").into()),
                }
            }
        };
        let _ = self.tx.send(Msg::QuietThumb {
            source,
            px,
            generation,
            path: result,
        });
    }

    /// Eagle 浏览/刷新扫描：默认复用内存目录；用户显式刷新才重读 Eagle。
    pub(super) fn run_eagle_gallery_scan(
        &mut self,
        repo_id: String,
        generation: u64,
        root: PathBuf,
        force_reload: bool,
        cancel: Arc<AtomicBool>,
    ) {
        let Some(library_root) = self.backend.as_ref().map(|backend| backend.info().root) else {
            let _ = self.tx.send(Msg::QuietGalleryScanned {
                repo_id,
                generation,
                result: Err(crate::i18n::t("尚未打开储存库").to_string()),
            });
            return;
        };
        if !force_reload && eagle_root_available(&root) {
            let cached = self.eagle.entries.get(&repo_id).and_then(|entry| {
                (entry.library_root == library_root && entry.repo_root == root)
                    .then(|| (entry.gallery.clone(), entry.folder_nav.clone(), entry.scan_ms))
            });
            if let Some((gallery, folder_nav, scan_ms)) = cached {
                let _ = self.tx.send(Msg::QuietGalleryScanned {
                    repo_id,
                    generation,
                    result: Ok(QuietGalleryOutcome {
                        root,
                        gallery,
                        scan_ms,
                        cache_used: true,
                        eagle_folders: Some(folder_nav),
                        skipped_links: 0,
                    }),
                });
                return;
            }
        }

        let tx = self.tx.clone();
        let started = Instant::now();
        let mut last_report = started - Duration::from_secs(1);
        let mut report = |progress: &EagleLoadProgress| {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            if last_report.elapsed() >= Duration::from_millis(150) {
                last_report = Instant::now();
                let _ = tx.send(Msg::QuietGalleryProgress {
                    repo_id: repo_id.clone(),
                    generation,
                    progress: ScanProgress {
                        phase: ScanPhase::Walking,
                        images: progress.visible,
                        docs_done: progress.scanned,
                        docs_total: 0,
                    },
                });
            }
            true
        };
        let outcome = load_eagle_entry(
            library_root,
            root.clone(),
            Some(&cancel),
            Some(&mut report),
        );
        match outcome {
            Ok(entry) => {
                let scan_ms = entry.scan_ms;
                let gallery = entry.gallery.clone();
                let folder_nav = entry.folder_nav.clone();
                self.eagle.entries.insert(repo_id.clone(), entry);
                let _ = self.tx.send(Msg::QuietGalleryScanned {
                    repo_id,
                    generation,
                    result: Ok(QuietGalleryOutcome {
                        root,
                        gallery,
                        scan_ms,
                        cache_used: false,
                        eagle_folders: Some(folder_nav),
                        skipped_links: 0,
                    }),
                });
            }
            Err(CoreError::Canceled) => {
                let _ = self
                    .tx
                    .send(Msg::QuietGalleryCanceled { repo_id, generation });
            }
            Err(error) => {
                // 离线/损坏/不可读：丢弃该仓库旧缓存，避免继续展示过期内容。
                self.eagle.entries.remove(&repo_id);
                let _ = self.tx.send(Msg::QuietGalleryScanned {
                    repo_id,
                    generation,
                    result: Err(error.to_string()),
                });
            }
        }
    }

    /// 汇总当前挂载 Eagle 仓库的统一搜索命中（缓存命中不重扫；缺失则按需加载一次）。
    /// 返回 `(命中页, 本次离线/不可用而未包含的 Eagle 仓库名称)`。
    pub(super) fn eagle_search_page(
        &mut self,
        library_root: &Path,
        query: &ExternalSearchQuery,
        repos: &[ExternalSearchRepo],
        limit: usize,
    ) -> (ExternalSearchPage, Vec<String>) {
        self.eagle.prune(library_root, repos);
        if !query.kinds.is_empty() && !query.kinds.contains(&ExternalRepoKind::Eagle) {
            return (ExternalSearchPage::default(), Vec::new());
        }
        // `query.tags` 是 Fullfold 本地标签筛选；Eagle 来源标签只读且不冒充本地标签，
        // 名称/来源标签/文件夹/备注仍由 `query.text` 在 EagleCatalog 内匹配。
        if !query.tags.is_empty() {
            return (ExternalSearchPage::default(), Vec::new());
        }
        let eagle_query = EagleSearchQuery {
            text: query.text.clone(),
            tags: Vec::new(),
            folder_id: None,
            include_subfolders: false,
            exts: query.exts.clone(),
            only_available: true,
        };
        let mut hits: Vec<ExternalSearchHit> = Vec::new();
        let mut total = 0usize;
        let mut offline: Vec<String> = Vec::new();
        for repo in repos
            .iter()
            .filter(|repo| repo.kind == ExternalRepoKind::Eagle)
        {
            if self.eagle.ensure_loaded(library_root, repo).is_err() {
                offline.push(repo.repo_name.clone());
                continue;
            }
            let Some(entry) = self.eagle.entries.get(&repo.repo_id) else {
                offline.push(repo.repo_name.clone());
                continue;
            };
            // 目录已按 modified_ms 倒序：每个仓库只需取前 `limit` 条候选，总数仍为真实完整计数。
            let page = entry.catalog.search(&eagle_query, 0, limit);
            total = total.saturating_add(page.total);
            let source_id = source_id_for_root(&repo.repo_root);
            for asset in page.hits {
                if !asset.original_available {
                    continue;
                }
                hits.push(eagle_search_hit(repo, &source_id, asset));
            }
        }
        hits.sort_by(|a, b| {
            b.mtime_ms
                .cmp(&a.mtime_ms)
                .then_with(|| a.rel.cmp(&b.rel))
                .then_with(|| a.source_id.cmp(&b.source_id))
        });
        let total = total.max(hits.len());
        if limit > 0 {
            hits.truncate(limit);
        }
        (ExternalSearchPage { hits, total }, offline)
    }
}

fn eagle_search_hit(
    repo: &ExternalSearchRepo,
    source_id: &str,
    asset: EagleAsset,
) -> ExternalSearchHit {
    ExternalSearchHit {
        source_id: source_id.to_string(),
        repo_id: repo.repo_id.clone(),
        repo_name: repo.repo_name.clone(),
        kind: ExternalRepoKind::Eagle,
        root: repo.repo_root.clone(),
        rel: asset_rel(&asset),
        name: asset.original_filename.clone(),
        title: asset.name.clone(),
        folder: asset.folder_paths.join(" / "),
        ext: asset.ext.clone(),
        // 来源标签不冒充 Fullfold 本地标签；text 搜索已覆盖来源标签。
        tags: Vec::new(),
        mtime_ms: asset.modified_ms,
        bytes: asset.bytes,
        width: asset.width,
        height: asset.height,
    }
}

/// 合并磁盘索引页与 Eagle 内存目录页：总数相加，命中按时间倒序并遵守页上限。
pub(super) fn merge_external_pages(
    mut base: ExternalSearchPage,
    extra: ExternalSearchPage,
    limit: usize,
) -> ExternalSearchPage {
    if extra.total == 0 && extra.hits.is_empty() {
        return base;
    }
    let total = base.total.saturating_add(extra.total);
    base.hits.extend(extra.hits);
    base.hits.sort_by(|a, b| {
        b.mtime_ms
            .cmp(&a.mtime_ms)
            .then_with(|| a.rel.cmp(&b.rel))
            .then_with(|| a.source_id.cmp(&b.source_id))
    });
    if limit > 0 {
        base.hits.truncate(limit);
    }
    ExternalSearchPage {
        hits: base.hits,
        total,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/eagle_ops_tests.rs"]
mod tests;
