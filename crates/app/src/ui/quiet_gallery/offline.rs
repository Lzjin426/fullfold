//! 四类本地目录预设离线（盘断开 / 目录移走 / 权限丢失）时的列表保留策略。

use crate::AppView;
use crate::ui::quiet_gallery_view::QuietGalleryPhase;

/// 本地预设仓库离线时如何保住列表：有当前列表直接保留；否则回退磁盘缓存索引；都没有才显示错误态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OfflinePreservePlan {
    KeepCurrentList,
    RestoreDiskCache,
    ShowError,
}

pub(crate) fn offline_preserve_plan(
    has_current_list: bool,
    has_disk_cache: bool,
) -> OfflinePreservePlan {
    if has_current_list {
        OfflinePreservePlan::KeepCurrentList
    } else if has_disk_cache {
        OfflinePreservePlan::RestoreDiskCache
    } else {
        OfflinePreservePlan::ShowError
    }
}

impl AppView {
    /// 本地预设扫描失败且目录不可用时：保留侧栏入口与已有列表/磁盘索引，仅温和灰态提示。
    pub(crate) fn preserve_list_for_offline_preset(&mut self, repo_id: &str, message: String) {
        self.quiet.offline_notice = Some(crate::i18n::t(
            "外部仓库暂时离线，已保留上次的列表；恢复连接后可重新连接。",
        ).to_string());
        let has_list = self.quiet.loaded_repo.as_deref() == Some(repo_id)
            && matches!(self.quiet.phase, QuietGalleryPhase::Ready(_));
        let cached = if has_list {
            None
        } else {
            self.lib.as_ref().and_then(|lib| {
                let root = std::path::PathBuf::from(
                    self.quiet
                        .repos
                        .iter()
                        .find(|r| r.id == repo_id)
                        .map(|r| r.path.as_str())
                        .unwrap_or(""),
                );
                let cache = fullfold_core::meta_dir(&lib.root)
                    .join("cache")
                    .join(crate::ui::quiet_gallery_view::quiet_repo_cache_name(repo_id));
                fullfold_core::quiet_gallery::load_cached_gallery(&cache, &root)
            })
        };
        match offline_preserve_plan(has_list, cached.is_some()) {
            OfflinePreservePlan::KeepCurrentList => {}
            OfflinePreservePlan::RestoreDiskCache => {
                if let Some((root, gallery)) = cached {
                    self.quiet.show_cached_gallery(repo_id, root, gallery);
                }
            }
            OfflinePreservePlan::ShowError => {
                self.quiet.phase = QuietGalleryPhase::Error(message);
            }
        }
        self.quiet.pending = false;
    }
}
