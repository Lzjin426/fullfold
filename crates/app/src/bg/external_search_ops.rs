//! 外部图片搜索 / 缩略图后台任务（桌面端）。
//!
//! 只在单一 bg 线程串行访问可删重建的 `external-search.db` 与标签记录文件；
//! 每次请求先回报已有索引结果，再按需同步未索引来源并回报更新结果。

use std::collections::HashMap;
use std::path::Path;

use super::*;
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
            Job::ExternalThumb { id, source, px } => {
                let result = if path_is_cloud_placeholder(&source) {
                    Err(crate::i18n::t("云端占位文件不自动下载").to_string())
                } else {
                    match &self.backend {
                        Some(b) => b.quiet_thumbnail(&source, px).map_err(err),
                        None => Err(crate::i18n::t("尚未打开储存库").to_string()),
                    }
                };
                let _ = self.tx.send(Msg::ExternalThumb { id, px, path: result });
            }
            _ => unreachable!("job routed to wrong worker"),
        }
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
        let mut active: Vec<ExternalSearchSource> = Vec::new();
        for repo in &repos {
            if repo.kind == ExternalRepoKind::ApplePhotos || !repo.available {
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
        let mut active_ids: Vec<String> = active.iter().map(|s| s.source_id.clone()).collect();
        let pending_sync: Vec<String> = sync_repos
            .iter()
            .filter(|id| active.iter().any(|source| &source.repo_id == *id))
            .cloned()
            .collect();

        if pending_sync.is_empty() {
            let result = index
                .search(&query, &active_ids, PAGE_LIMIT, 0)
                .map_err(err);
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
            .map_err(err);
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
                .map_err(err);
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
            .map_err(err);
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
