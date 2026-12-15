//! Low-priority external vault image counting (Quiet / Obsidian / local folder / Apple 照片).

/// 只数图片/视频总数，不构建界面状态：供启动后后台静默快刷侧栏计数与缓存。
pub(super) fn scan_repo_count(
    root: &std::path::Path,
    cache: &std::path::Path,
    kind: fullfold_core::config::settings::ExternalRepoKind,
) -> Result<Option<usize>, String> {
    let outcome = match kind {
        fullfold_core::config::settings::ExternalRepoKind::Quiet => {
            fullfold_core::quiet_gallery::scan_with_progress(
                root,
                Some(cache),
                &mut |_: &fullfold_core::quiet_gallery::ScanProgress| true,
            )
            .map(|scan| Some(scan.gallery.total_images))
            .map_err(|e| e.to_string())
        }
        fullfold_core::config::settings::ExternalRepoKind::Obsidian
        | fullfold_core::config::settings::ExternalRepoKind::Folder => {
            fullfold_core::external_source::scan_images_with_progress(
                root,
                &mut |_: &fullfold_core::quiet_gallery::ScanProgress| true,
            )
            .map(|gallery| Some(gallery.total_images))
            .map_err(|e| e.to_string())
        }
        // 启动 1.2s 静默快刷：只做 O(1) PHFetchResult.count；未授权直接跳过，绝不枚举全库。
        fullfold_core::config::settings::ExternalRepoKind::ApplePhotos => {
            Ok(crate::platform::apple_photos::asset_count_lightweight())
        }
    };
    outcome
}
