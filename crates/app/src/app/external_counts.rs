//! Startup silent refresh of mounted external-vault image counts.
//!
//! The sidebar shows the last persisted `cached_item_count` immediately on
//! launch; ~1.2 s after startup a low-priority background job re-counts every
//! mounted external repo (Quiet / Obsidian / local folder) and updates the
//! sidebar count + persisted cache if images were added or removed.

use crate::*;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 启动后延迟多久再派发静默计数快刷（避开首屏渲染与列表首查）。
const COUNT_REFRESH_DELAY: Duration = Duration::from_millis(1200);

impl AppView {
    /// 主窗口启动后稍延迟派发一次后台静默计数快刷；不阻塞首屏。
    pub(crate) fn schedule_external_repo_count_refresh(&mut self, cx: &mut Context<Self>) {
        #[cfg(not(target_family = "wasm"))]
        {
            if self.quiet.repos.is_empty() {
                return;
            }
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(COUNT_REFRESH_DELAY).await;
                let _ = this.update(cx, |this, cx| {
                    this.start_external_repo_count_refresh(cx);
                });
            })
            .detach();
        }
        #[cfg(target_family = "wasm")]
        let _ = cx;
    }

    /// 对每个已挂载且当前未被查看/未在刷新中的外部仓库派发一个后台计数任务。
    pub(crate) fn start_external_repo_count_refresh(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_family = "wasm")]
        {
            let _ = cx;
            return;
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let Some(lib) = self.lib.clone() else {
                return;
            };
            let meta_cache = fullfold_core::meta_dir(&lib.root).join("cache");
            let mut jobs = Vec::new();
            for repo in &self.quiet.repos {
                if !repo.available
                    || self.quiet.count_scans_inflight.contains(&repo.id)
                    || self.quiet.loaded_repo.as_deref() == Some(repo.id.as_str())
                {
                    continue;
                }
                if repo.kind == fullfold_core::config::settings::ExternalRepoKind::ApplePhotos
                    && self.quiet.apple.permission_checked
                    && !self.quiet.apple.permission.can_read()
                {
                    continue;
                }
                let scan_root = match repo.kind {
                    fullfold_core::config::settings::ExternalRepoKind::Obsidian => {
                        fullfold_core::external_source::obsidian_scan_root(Path::new(&repo.path))
                    }
                    _ => PathBuf::from(&repo.path),
                };
                jobs.push((repo.id.clone(), scan_root, repo.kind));
            }
            for (repo_id, root, kind) in jobs {
                let cache = meta_cache.join(ui::quiet_gallery_view::quiet_repo_cache_name(&repo_id));
                self.quiet.count_scans_inflight.insert(repo_id.clone());
                self.bg.send(Job::ExternalRepoCountScan {
                    repo_id,
                    root,
                    cache,
                    kind,
                });
            }
            let _ = cx;
        }
    }

    /// 后台计数快刷落地：只更新侧栏计数与持久化缓存，绝不改动当前视图。
    pub(crate) fn apply_external_repo_count_scan(
        &mut self,
        repo_id: String,
        result: std::result::Result<Option<usize>, String>,
        cx: &mut Context<Self>,
    ) {
        self.quiet.count_scans_inflight.remove(&repo_id);
        let Ok(Some(count)) = result else {
            cx.notify();
            return;
        };
        if !self.quiet.repos.iter().any(|repo| repo.id == repo_id) {
            return;
        }
        if let Some(repo) = self.quiet.repos.iter_mut().find(|repo| repo.id == repo_id) {
            repo.available = true;
        }
        if state::quiet::apply_repo_count(&mut self.quiet.repo_counts, &repo_id, count) {
            self.persist_quiet_repos();
        }
        cx.notify();
    }
}
