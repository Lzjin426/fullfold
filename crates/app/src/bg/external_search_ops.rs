//! 外部图片搜索 / 缩略图后台任务（桌面端）。
//!
//! 只在单一 bg 线程串行访问可删重建的 `external-search.db` 与标签记录文件；
//! 每次请求先回报已有索引结果，再按需同步未索引来源并回报更新结果。

use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::*;
use super::eagle_ops::merge_external_pages;
use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::external_search::{
    ExternalSearchIndex, ExternalSearchPage, ExternalSearchQuery, ExternalSearchSource,
};
use fullfold_core::external_tags::{path_is_cloud_placeholder, source_id_for_root, ExternalTagStore};

const PAGE_LIMIT: usize = 50_000;

impl Worker {
    fn library_root_is(&self, expected: &Path) -> bool {
        self.backend
            .as_ref()
            .is_some_and(|backend| backend.info().root == expected)
    }

    fn send_external_results(
        &self,
        library_root: &Path,
        generation: u64,
        round: u64,
        complete: bool,
        synced_repos: Vec<String>,
        result: std::result::Result<ExternalSearchPage, String>,
    ) {
        let _ = self.tx.send(Msg::ExternalSearchResults {
            library_root: library_root.to_path_buf(),
            generation,
            round,
            complete,
            synced_repos,
            result,
        });
    }

    pub(super) fn run_external_search_ops(&mut self, job: Job) {
        match job {
            Job::ExternalSearch {
                library_root,
                generation,
                round,
                query,
                repos,
                sync_repos,
            } => self.run_external_search(
                library_root,
                generation,
                round,
                query,
                repos,
                sync_repos,
            ),
            Job::PanelExternalSearch {
                library_root,
                generation,
                query,
                repos,
                sync_repos,
            } => self.run_panel_external_search(
                library_root,
                generation,
                query,
                repos,
                sync_repos,
            ),
            Job::ExternalTagCounts {
                library_root,
                generation,
                repos,
            } => {
                let result = (|| -> std::result::Result<HashMap<String, usize>, String> {
                    if !self.library_root_is(&library_root) {
                        return Err(String::new());
                    }
                    let active = collect_active_external_sources(&repos);
                    let active_ids: Vec<String> =
                        active.iter().map(|source| source.source_id.clone()).collect();
                    if active_ids.is_empty()
                        || !fullfold_core::external_search::search_index_path(&library_root)
                            .is_file()
                    {
                        return Ok(HashMap::new());
                    }
                    let index = ExternalSearchIndex::open(&library_root).map_err(err)?;
                    index.tag_counts(&active_ids).map_err(err)
                })();
                // 切库后的旧请求结果静默丢弃；同一库正常回包。
                if !matches!(&result, Err(message) if message.is_empty()) {
                    let _ = self.tx.send(Msg::ExternalTagCounts {
                        library_root,
                        generation,
                        result,
                    });
                }
            }
            Job::EagleCatalogDrop { repo_id } => {
                self.eagle.drop_repo(&repo_id);
            }
            Job::ExternalThumb { id, source, px, generation } => {
                let result = if path_is_cloud_placeholder(&source) {
                    Err(crate::i18n::t("云端占位文件不自动下载").to_string())
                } else {
                    // Eagle 来源复用核心最终读取校验：拒绝缺失/受保护/符号链接/越界路径。
                    let target = match self.eagle.validate_thumb_source(&source) {
                        Some(Err(message)) => Err(message),
                        Some(Ok(validated)) => Ok(validated),
                        None => Ok(source.clone()),
                    };
                    match target {
                        Ok(target) => match &self.backend {
                            Some(b) => b.quiet_thumbnail(&target, px).map_err(err),
                            None => Err(crate::i18n::t("尚未打开储存库").to_string()),
                        },
                        Err(message) => Err(message),
                    }
                };
                let _ = self.tx.send(Msg::ExternalThumb { id, px, generation, path: result });
            }
            _ => unreachable!("job routed to wrong worker"),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn send_panel_results(
        &self,
        library_root: &Path,
        generation: u64,
        complete: bool,
        synced_repos: Vec<String>,
        offline_repos: Vec<String>,
        failed_repos: Vec<String>,
        result: std::result::Result<ExternalSearchPage, String>,
    ) {
        let _ = self.tx.send(Msg::PanelExternalSearchResults {
            library_root: library_root.to_path_buf(),
            generation,
            complete,
            synced_repos,
            offline_repos,
            failed_repos,
            result,
        });
    }

    fn run_panel_external_search(
        &mut self,
        library_root: PathBuf,
        generation: u64,
        query: ExternalSearchQuery,
        repos: Vec<ExternalSearchRepo>,
        sync_repos: Vec<String>,
    ) {
        const PANEL_PAGE_LIMIT: usize = 60;
        if !self.library_root_is(&library_root) {
            return;
        }
        let store = match ExternalTagStore::open(&library_root) {
            Ok(store) => store,
            Err(error) => {
                self.send_panel_results(
                    &library_root,
                    generation,
                    true,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Err(error.to_string()),
                );
                return;
            }
        };
        let mut index = match ExternalSearchIndex::open(&library_root) {
            Ok(index) => index,
            Err(error) => {
                self.send_panel_results(
                    &library_root,
                    generation,
                    true,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Err(error.to_string()),
                );
                return;
            }
        };
        let active = collect_active_external_sources(&repos);
        let (eagle_page, eagle_offline) =
            self.eagle_search_page(&library_root, &query, &repos, PANEL_PAGE_LIMIT);
        let merge_eagle = |page: ExternalSearchPage| {
            let mut merged = merge_external_pages(page, eagle_page.clone(), PANEL_PAGE_LIMIT);
            // 仅对最终限量页按需补本地文件头尺寸：既有索引同样生效，不改索引/来源/总数。
            merged.fill_missing_local_dimensions();
            merged
        };
        let mut offline_repos: Vec<String> = repos
            .iter()
            .filter(|repo| {
                !matches!(
                    repo.kind,
                    ExternalRepoKind::ApplePhotos | ExternalRepoKind::Eagle
                ) && !active.iter().any(|source| source.repo_id == repo.repo_id)
            })
            .map(|repo| repo.repo_name.clone())
            .collect();
        offline_repos.extend(eagle_offline);
        let mut failed_repos: Vec<String> = Vec::new();
        let mut active_ids: Vec<String> = active.iter().map(|s| s.source_id.clone()).collect();
        let pending_sync: Vec<String> = sync_repos
            .iter()
            .filter(|id| active.iter().any(|source| &source.repo_id == *id))
            .cloned()
            .collect();
        if pending_sync.is_empty() {
            let result = index
                .search(&query, &active_ids, PANEL_PAGE_LIMIT, 0)
                .map_err(err)
                .map(merge_eagle);
            self.send_panel_results(
                &library_root,
                generation,
                true,
                Vec::new(),
                offline_repos,
                failed_repos,
                result,
            );
            return;
        }
        let initial = index
            .search(&query, &active_ids, PANEL_PAGE_LIMIT, 0)
            .map_err(err)
            .map(merge_eagle);
        self.send_panel_results(
            &library_root,
            generation,
            false,
            Vec::new(),
            offline_repos.clone(),
            failed_repos.clone(),
            initial,
        );
        let mut synced = Vec::new();
        for repo_id in pending_sync {
            let Some(source) = active.iter().find(|s| s.repo_id == repo_id).cloned() else {
                continue;
            };
            match index.sync_source(&source, &store) {
                Ok(_) => synced.push(repo_id),
                Err(_) => {
                    active_ids.retain(|id| id != &source.source_id);
                    failed_repos.push(source.repo_name.clone());
                }
            }
            let current = index
                .search(&query, &active_ids, PANEL_PAGE_LIMIT, 0)
                .map_err(err)
                .map(merge_eagle);
            self.send_panel_results(
                &library_root,
                generation,
                false,
                synced.clone(),
                offline_repos.clone(),
                failed_repos.clone(),
                current,
            );
        }
        let final_page = index
            .search(&query, &active_ids, PANEL_PAGE_LIMIT, 0)
            .map_err(err)
            .map(merge_eagle);
        self.send_panel_results(
            &library_root,
            generation,
            true,
            synced,
            offline_repos,
            failed_repos,
            final_page,
        );
    }

    fn run_external_search(
        &mut self,
        library_root: PathBuf,
        generation: u64,
        round: u64,
        query: ExternalSearchQuery,
        repos: Vec<ExternalSearchRepo>,
        sync_repos: Vec<String>,
    ) {
        if !self.library_root_is(&library_root) {
            // 切库前旧请求的结果全部丢弃。
            return;
        }
        let store = match ExternalTagStore::open(&library_root) {
            Ok(store) => store,
            Err(error) => {
                self.send_external_results(
                    &library_root,
                    generation,
                    round,
                    true,
                    Vec::new(),
                    Err(error.to_string()),
                );
                return;
            }
        };
        let mut index = match ExternalSearchIndex::open(&library_root) {
            Ok(index) => index,
            Err(error) => {
                self.send_external_results(
                    &library_root,
                    generation,
                    round,
                    true,
                    Vec::new(),
                    Err(error.to_string()),
                );
                return;
            }
        };

        // 活跃来源：已挂载、非 Apple、扫描根存在且目录可读；断盘/撤挂/不可读直接排除，
        // 结果随之隐藏，但不删除索引行或标签记录。
        let active = collect_active_external_sources(&repos);
        let (eagle_page, _) =
            self.eagle_search_page(&library_root, &query, &repos, PAGE_LIMIT);
        let merge_eagle = |page: ExternalSearchPage| {
            merge_external_pages(page, eagle_page.clone(), PAGE_LIMIT)
        };
        let mut active_ids: Vec<String> = active.iter().map(|s| s.source_id.clone()).collect();
        let pending_sync: Vec<String> = sync_repos
            .iter()
            .filter(|id| active.iter().any(|source| &source.repo_id == *id))
            .cloned()
            .collect();

        if pending_sync.is_empty() {
            let result = index
                .search(&query, &active_ids, PAGE_LIMIT, 0)
                .map_err(err)
                .map(merge_eagle);
            self.send_external_results(
                &library_root,
                generation,
                round,
                true,
                Vec::new(),
                result,
            );
            return;
        }

        // 首批：先用已有索引返回可立刻展示的结果，界面无需等后台扫盘。
        let initial = index
            .search(&query, &active_ids, PAGE_LIMIT, 0)
            .map_err(err)
            .map(merge_eagle);
        self.send_external_results(&library_root, generation, round, false, Vec::new(), initial);

        let mut synced = Vec::new();
        for repo_id in pending_sync {
            let Some(source) = active.iter().find(|s| s.repo_id == repo_id).cloned() else {
                continue;
            };
            match index.sync_source(&source, &store) {
                Ok(_) => synced.push(repo_id),
                Err(_) => {
                    // 同步失败（中途断开/不可读）：本次查询排除该来源，旧记录保持原样。
                    active_ids.retain(|id| id != &source.source_id);
                }
            }
            let current = index
                .search(&query, &active_ids, PAGE_LIMIT, 0)
                .map_err(err)
                .map(merge_eagle);
            self.send_external_results(
                &library_root,
                generation,
                round,
                false,
                synced.clone(),
                current,
            );
        }
        let final_page = index
            .search(&query, &active_ids, PAGE_LIMIT, 0)
            .map_err(err)
            .map(merge_eagle);
        self.send_external_results(
            &library_root,
            generation,
            round,
            true,
            synced,
            final_page,
        );
    }
}

/// 过滤本次查询可用的外部来源（后台线程只读根目录属性，不扫盘、不删除任何索引或标签记录）。
///
/// 候选根路径随请求进入后台后统一在这里做 `is_dir`/`read_dir` 判断，不信任界面线程
/// 可能缓存的失联状态：离线启动后根目录重新可读时，显式查询/面板查询/标签计数都能恢复。
fn collect_active_external_sources(repos: &[ExternalSearchRepo]) -> Vec<ExternalSearchSource> {
    let mut active: Vec<ExternalSearchSource> = Vec::new();
    for repo in repos {
        if matches!(
            repo.kind,
            ExternalRepoKind::ApplePhotos | ExternalRepoKind::Eagle
        ) {
            continue;
        }
        if repo.scan_root.as_os_str().is_empty()
            || !repo.scan_root.is_dir()
            || std::fs::read_dir(&repo.scan_root).is_err()
        {
            continue;
        }
        active.push(ExternalSearchSource {
            source_id: source_id_for_root(&repo.scan_root),
            repo_id: repo.repo_id.clone(),
            repo_name: repo.repo_name.clone(),
            kind: repo.kind,
            root: repo.scan_root.clone(),
            display_base: repo.repo_root.clone(),
        });
    }
    active
}

/// Eagle 选中导入的最终读取点校验：复用核心可见性/当前合法普通主文件校验，
/// 逐条拒绝缺失、隐藏/受保护、符号链接或越界路径，并把导入源替换为校验后的原图路径。
pub(super) fn validate_eagle_import_sources(
    sources: Vec<ImportSource>,
    checks: &[crate::bg::EagleOriginalCheck],
) -> std::result::Result<Vec<ImportSource>, String> {
    if checks.is_empty() {
        return Ok(sources);
    }
    let mut replacements: HashMap<PathBuf, PathBuf> = HashMap::new();
    for check in checks {
        let validated = fullfold_core::eagle_library::EagleLibrary::open(&check.root)
            .and_then(|library| library.validate_original_rel(&check.rel))
            .map_err(|error| error.to_string())?;
        replacements.insert(check.path.clone(), validated);
    }
    let mut unmatched: HashSet<PathBuf> = replacements.keys().cloned().collect();
    let mapped = sources
        .into_iter()
        .map(|source| match source {
            ImportSource::Paths(paths) => ImportSource::Paths(
                paths
                    .into_iter()
                    .map(|path| match replacements.get(&path) {
                        Some(validated) => {
                            unmatched.remove(&path);
                            validated.clone()
                        }
                        None => path,
                    })
                    .collect(),
            ),
            other => other,
        })
        .collect();
    if !unmatched.is_empty() {
        return Err(crate::i18n::t("Eagle 导入路径与校验条目不一致").to_string());
    }
    Ok(mapped)
}

/// 外部导入前按当前库外部标签记录核对每张图片的标签；只对实际带记录的图片按需读盘。
pub(super) fn resolve_external_import_tags(
    library_root: &Path,
    entries: &[ExternalImportTagEntry],
) -> HashMap<PathBuf, Vec<String>> {
    let mut out = HashMap::new();
    if entries.is_empty() {
        return out;
    }
    let Ok(store) = ExternalTagStore::open(library_root) else {
        return out;
    };
    for entry in entries {
        let tags = match store.resolve_snapshot(&entry.root, &entry.rel) {
            fullfold_core::external_tags::ImageTagSnapshot::Verified(verified) => verified.tags,
            _ => Vec::new(),
        };
        if !tags.is_empty() {
            out.insert(entry.path.clone(), tags);
        }
    }
    out
}

#[cfg(test)]
mod active_source_tests {
    use super::collect_active_external_sources;
    use crate::bg::ExternalSearchRepo;
    use fullfold_core::config::settings::ExternalRepoKind;
    use std::path::PathBuf;

    fn repo(id: &str, kind: ExternalRepoKind, root: PathBuf) -> ExternalSearchRepo {
        ExternalSearchRepo {
            repo_id: id.to_string(),
            repo_name: id.to_string(),
            kind,
            scan_root: root.clone(),
            repo_root: root,
        }
    }

    #[test]
    fn unavailable_missing_unreadable_apple_and_eagle_sources_are_excluded_without_deleting() {
        let dir = tempfile::tempdir().unwrap();
        let ok_root = dir.path().join("ok");
        std::fs::create_dir_all(&ok_root).unwrap();
        let file_root = dir.path().join("not-a-dir");
        std::fs::write(&file_root, b"x").unwrap();
        let repos = vec![
            repo("ok", ExternalRepoKind::Folder, ok_root.clone()),
            repo("apple", ExternalRepoKind::ApplePhotos, ok_root.clone()),
            repo("eagle", ExternalRepoKind::Eagle, ok_root.clone()),
            repo("gone", ExternalRepoKind::Obsidian, dir.path().join("gone")),
            repo("file", ExternalRepoKind::Folder, file_root),
            repo("empty", ExternalRepoKind::Folder, PathBuf::new()),
        ];
        let active = collect_active_external_sources(&repos);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].repo_id, "ok");
        assert_eq!(active[0].root, ok_root);
        assert_eq!(active[0].kind, ExternalRepoKind::Folder);
        // 过滤只发生在内存列表，不删除原有仓库目录或记录。
        assert!(repos.iter().any(|r| r.repo_id == "gone"));
        assert!(dir.path().join("gone").exists() == false);
    }

    #[test]
    fn background_probe_recovers_root_became_readable_without_ui_state() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("reconnected");
        let repos = vec![repo("repo", ExternalRepoKind::Folder, root.clone())];
        // 离线启动时根目录不存在：后台判定为不活跃，结果隐藏。
        assert!(collect_active_external_sources(&repos).is_empty());
        // 根目录恢复后，下一次显式查询/标签计数在后台重新识别来源，无需界面探测。
        std::fs::create_dir_all(&root).unwrap();
        let active = collect_active_external_sources(&repos);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].repo_id, "repo");
    }
}
