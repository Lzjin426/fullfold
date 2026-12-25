//! Low-priority external vault image counting (Quiet / Obsidian / local folder / Apple 照片).

/// 只数图片/视频总数，不构建界面状态：供启动后后台静默快刷侧栏计数与缓存。
pub(super) fn scan_repo_count(
    root: &std::path::Path,
    _cache: &std::path::Path,
    kind: fullfold_core::config::settings::ExternalRepoKind,
) -> Result<Option<usize>, String> {
    let outcome = match kind {
        fullfold_core::config::settings::ExternalRepoKind::Quiet => {
            fullfold_core::quiet_gallery::count_assets_lightweight(root).map(Some)
        }
        fullfold_core::config::settings::ExternalRepoKind::Obsidian
        | fullfold_core::config::settings::ExternalRepoKind::Folder => {
            fullfold_core::external_source::count_images_lightweight(root).map(Some)
        }
        fullfold_core::config::settings::ExternalRepoKind::Logseq
        | fullfold_core::config::settings::ExternalRepoKind::SiYuan
        | fullfold_core::config::settings::ExternalRepoKind::Screenshots
        | fullfold_core::config::settings::ExternalRepoKind::Telegram => {
            let preset = fullfold_core::external_presets::FolderPreset::from_repo_kind(kind)
                .unwrap_or(fullfold_core::external_presets::FolderPreset::Any);
            fullfold_core::external_presets::count_preset_dir(preset, root)
                .map(|(count, _stats)| Some(count))
        }
        // 启动 1.2s 静默快刷：只做 O(1) PHFetchResult.count；未授权直接跳过，绝不枚举全库。
        fullfold_core::config::settings::ExternalRepoKind::ApplePhotos => {
            Ok(crate::platform::apple_photos::asset_count_lightweight())
        }
        // Eagle 不做启动/静默计数扫描：仅用户显式打开或刷新仓库时按需加载内存目录。
        fullfold_core::config::settings::ExternalRepoKind::Eagle => Ok(None),
    };
    outcome
}
