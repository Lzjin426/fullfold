//! Startup silent refresh of mounted external-vault image counts.
//!
//! The sidebar shows the last persisted `cached_item_count` immediately on
//! launch; ~1.2 s after startup a low-priority background job re-counts every
//! mounted external repo (Quiet / Obsidian / local folder) and updates the
//! sidebar count + persisted cache if images were added or removed.

use crate::*;
use fullfold_core::config::settings::ExternalRepoKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 启动后延迟多久再派发静默计数快刷（避开首屏渲染与列表首查）。
const COUNT_REFRESH_DELAY: Duration = Duration::from_millis(1200);

pub(crate) fn apple_count_reply_is_current(
    stamp: (u64, u64),
    foreground_epoch: Option<u64>,
    generation: u64,
) -> bool {
    foreground_epoch.map(|epoch| (epoch, generation)) == Some(stamp)
}

impl state::quiet::ApplePhotosState {
    pub(crate) fn count_is_current(&self, foreground_epoch: Option<u64>) -> bool {
        foreground_epoch.is_some() && self.count_epoch == foreground_epoch
    }

    pub(crate) fn count_refresh_stamp(
        &self,
        foreground_epoch: Option<u64>,
        generation: u64,
        inflight: Option<(u64, u64)>,
    ) -> Option<(u64, u64)> {
        foreground_epoch
            .map(|epoch| (epoch, generation))
            .filter(|stamp| !self.count_is_current(foreground_epoch) && Some(*stamp) != inflight)
    }
}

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
                let _ = this.update(cx, |this, _| {
                    this.start_external_repo_count_refresh(false);
                });
            })
            .detach();
        }
        #[cfg(target_family = "wasm")]
        let _ = cx;
    }

    /// 启动时刷新各外部仓库，切回前台时只按需刷新 Apple 侧栏数。
    pub(crate) fn start_external_repo_count_refresh(&mut self, apple_only: bool) {
        #[cfg(target_family = "wasm")]
        let _ = apple_only;
        #[cfg(not(target_family = "wasm"))]
        {
            let Some(lib) = self.lib.as_ref() else {
                return;
            };
            let meta_cache = fullfold_core::meta_dir(&lib.root).join("cache");
            let foreground = crate::platform::apple_photos::active_foreground_epoch();
            let viewing_apple = self.quiet_gallery_active() && self.is_apple_repo_active();
            for repo in &self.quiet.repos {
                let is_apple = repo.kind == ExternalRepoKind::ApplePhotos;
                // Eagle 使用按需内存目录：启动/回焦不做默认全库扫描，计数由用户显式打开或刷新后更新。
                if repo.kind == ExternalRepoKind::Eagle {
                    continue;
                }
                if !repo.available || (apple_only && !is_apple) {
                    continue;
                }
                let inflight = self.quiet.count_scans_inflight.get(&repo.id).copied();
                let stamp = if is_apple {
                    if viewing_apple {
                        continue;
                    }
                    let Some(stamp) = self.quiet.apple.count_refresh_stamp(
                        foreground,
                        self.quiet.scan_generation,
                        inflight.flatten(),
                    ) else {
                        continue;
                    };
                    Some(stamp)
                } else {
                    if inflight.is_some()
                        || self.quiet.loaded_repo.as_deref() == Some(repo.id.as_str())
                    {
                        continue;
                    }
                    None
                };
                let root = match repo.kind {
                    ExternalRepoKind::Obsidian => {
                        fullfold_core::external_source::obsidian_scan_root(Path::new(&repo.path))
                    }
                    _ => PathBuf::from(&repo.path),
                };
                let cache = meta_cache.join(ui::quiet_gallery_view::quiet_repo_cache_name(&repo.id));
                self.quiet.count_scans_inflight.insert(repo.id.clone(), stamp);
                self.bg.send(Job::ExternalRepoCountScan {
                    repo_id: repo.id.clone(),
                    apple_stamp: stamp,
                    root,
                    cache,
                    kind: repo.kind,
                });
            }
        }
    }

    /// 后台计数快刷落地：只更新侧栏计数与持久化缓存，绝不改动当前视图。
    pub(crate) fn apply_external_repo_count_scan(
        &mut self,
        repo_id: String,
        apple_stamp: Option<(u64, u64)>,
        result: std::result::Result<Option<usize>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.quiet.count_scans_inflight.get(&repo_id).copied() != Some(apple_stamp) {
            return;
        }
        self.quiet.count_scans_inflight.remove(&repo_id);
        let Some(repo) = self.quiet.repos.iter_mut().find(|repo| repo.id == repo_id) else {
            return;
        };
        if repo.kind == ExternalRepoKind::ApplePhotos {
            let Some(stamp) = apple_stamp else {
                return;
            };
            if !apple_count_reply_is_current(
                stamp,
                crate::platform::apple_photos::active_foreground_epoch(),
                self.quiet.scan_generation,
            ) {
                return;
            }
            match result {
                Ok(Some(count)) => {
                    self.quiet.apple.count_epoch = Some(stamp.0);
                    self.quiet.repo_counts.insert(repo_id, count);
                }
                _ => {
                    self.quiet.apple.count_epoch = None;
                    self.quiet.repo_counts.remove(&repo_id);
                }
            }
        } else if let Ok(Some(count)) = result {
            repo.available = true;
            if state::quiet::apply_repo_count(&mut self.quiet.repo_counts, &repo_id, count) {
                self.persist_quiet_repos();
            }
        }
        cx.notify();
    }
}
