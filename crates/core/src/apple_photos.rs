//! Apple / iCloud 照片只读源的跨平台数据模型与纯逻辑。
//!
//! 原生 PhotoKit 调用集中在桌面端 `platform::apple_photos`；这里只保留可单测的
//! 权限状态、固定两项视图（全部照片 / 个人收藏）与图库模型转换，网页版也可编译。

use crate::quiet_gallery::{QuietGallery, QuietImage};

/// Apple 照片库授权状态（数值与 `PHAuthorizationStatus` 一一对应）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhotoPermission {
    /// 尚未询问；界面展示引导卡片与「连接 Apple 照片」按钮。
    NotDetermined,
    /// 系统受限（家长控制 / 设备管理）；只能引导去系统设置。
    Restricted,
    /// 用户明确拒绝；界面提供「前往系统设置开启」。
    Denied,
    /// 已授权完整照片库。
    Authorized,
    /// 仅可访问用户挑选的部分照片（limited）。
    Limited,
}

impl PhotoPermission {
    /// 从 PhotoKit 原始整数值转换；未知值按未决定处理，绝不误判为已授权。
    pub fn from_raw(raw: i64) -> Self {
        match raw {
            1 => PhotoPermission::Restricted,
            2 => PhotoPermission::Denied,
            3 => PhotoPermission::Authorized,
            4 => PhotoPermission::Limited,
            _ => PhotoPermission::NotDetermined,
        }
    }

    /// 是否可以读取照片元数据与缩略图。
    pub fn can_read(self) -> bool {
        matches!(self, PhotoPermission::Authorized | PhotoPermission::Limited)
    }

    /// 是否为部分授权。
    pub fn is_limited(self) -> bool {
        matches!(self, PhotoPermission::Limited)
    }

    /// 是否被拒或受限（需要系统设置退路）。
    pub fn is_blocked(self) -> bool {
        matches!(self, PhotoPermission::Denied | PhotoPermission::Restricted)
    }

    /// 是否需要先弹出系统授权询问。
    pub fn needs_request(self) -> bool {
        matches!(self, PhotoPermission::NotDetermined)
    }
}

/// 界面分流计划：把权限四态映射成清晰的单一动作，界面只按计划渲染。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionPlan {
    /// 未决定：展示引导卡片 + 主按钮「连接 Apple 照片」。
    RequestAccess,
    /// 已授权：直接展示照片网格。
    Browse,
    /// 部分授权：展示网格 + 温和轻提示与「管理可访问照片」入口。
    BrowseLimited,
    /// 拒绝 / 受限：展示说明 + 「前往系统设置开启」。
    OpenSystemSettings,
}

/// 按当前授权状态给出界面分流计划。
pub fn permission_plan(status: PhotoPermission) -> PermissionPlan {
    match status {
        PhotoPermission::NotDetermined => PermissionPlan::RequestAccess,
        PhotoPermission::Authorized => PermissionPlan::Browse,
        PhotoPermission::Limited => PermissionPlan::BrowseLimited,
        PhotoPermission::Denied | PhotoPermission::Restricted => {
            PermissionPlan::OpenSystemSettings
        }
    }
}

/// 固定的两项视图：全部照片 / 个人收藏（不做相簿树）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ApplePhotosView {
    /// 全部照片（含照片与视频）。
    #[default]
    All,
    /// 个人收藏。
    Favorites,
}

impl ApplePhotosView {
    /// 两个固定视图的顺序（顶部切换条按此顺序渲染）。
    pub const ALL: [ApplePhotosView; 2] = [ApplePhotosView::All, ApplePhotosView::Favorites];

    /// 稳定短名（持久化与测试用）。
    pub fn as_str(self) -> &'static str {
        match self {
            ApplePhotosView::All => "all",
            ApplePhotosView::Favorites => "favorites",
        }
    }

    /// 宽容解析：未知值回退「全部照片」。
    pub fn from_wire(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "favorites" | "favourite" | "favorites-only" | "收藏" => ApplePhotosView::Favorites,
            _ => ApplePhotosView::All,
        }
    }

    /// 该条目是否属于当前视图。
    pub fn matches(self, image: &QuietImage) -> bool {
        match self {
            ApplePhotosView::All => true,
            ApplePhotosView::Favorites => image.favorite,
        }
    }

    /// 中文界面源文案（同时作为 i18n 词典键）。
    pub fn label(self) -> &'static str {
        match self {
            ApplePhotosView::All => "全部照片",
            ApplePhotosView::Favorites => "个人收藏",
        }
    }
}

/// 从 PhotoKit 读出的单条照片/视频元数据（不携带任何原始像素）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplePhotoAsset {
    /// `PHAsset.localIdentifier`（PhotoKit 稳定句柄，用于按需拉取缩略图/原件）。
    pub local_id: String,
    /// 原始文件名（含扩展名，如 `IMG_1234.HEIC` / `IMG_1234.MOV`）。
    pub filename: String,
    /// 像素宽。
    pub width: u32,
    /// 像素高。
    pub height: u32,
    /// 视频时长（毫秒）；照片为 0。
    pub duration_ms: u64,
    /// 是否为视频。
    pub is_video: bool,
    /// 是否为截屏（PhotoKit `mediaSubtypes` 含 Screenshot 位）。
    pub is_screenshot: bool,
    /// 是否为实况照片（PhotoKit `mediaSubtypes` 含 Live Photo 位；视频恒为 false）。
    pub is_live_photo: bool,
    /// 是否已加入个人收藏。
    pub is_favorite: bool,
    /// 创建时间（Unix 毫秒），用作「未分类」排序与条目 mtime。
    pub created_ms: i64,
    /// 原始文件大小（字节；拿不到为 0）。
    pub bytes: u64,
}

/// 从 PhotoKit 读出的单个用户相簿只读元数据（仅含当前授权范围内可见资产 ID）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplePhotoAlbum {
    /// `PHAssetCollection.localIdentifier`。
    pub id: String,
    /// 相簿标题（`localizedTitle`）。
    pub title: String,
    /// 该相簿内在当前授权范围内可见的 `PHAsset.localIdentifier` 列表。
    pub asset_ids: Vec<String>,
}

/// PhotoKit 按需读取的相簿快照：用户相簿 + 系统真实「最近添加」智能相簿（`SmartAlbumRecentlyAdded`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplePhotoAlbumsSnapshot {
    /// 当前授权范围内含至少 1 条可见资产的用户相簿。
    pub albums: Vec<ApplePhotoAlbum>,
    /// 系统「最近添加」智能相簿内的可见资产 `localIdentifier`（按 PhotoKit 原序；不可用时为空，绝不用拍摄时间冒充）。
    pub recently_added_ids: Vec<String>,
}

/// 从条目持久化 `source_path` 中提取 Apple 照片 `localIdentifier`；
/// 仅精确匹配 `APPLE_PHOTO_SOURCE_PREFIX`，绝不按文件名猜测。
pub fn apple_local_id_from_source_path(path: &str) -> Option<&str> {
    let id = path.strip_prefix(crate::quiet_gallery::APPLE_PHOTO_SOURCE_PREFIX)?;
    (!id.is_empty()).then_some(id)
}

/// 由 localIdentifier 生成稳定的图库相对键（避免把含 `/` 的系统 ID 直接当路径）。
pub fn apple_photo_rel(local_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(local_id.as_bytes());
    let mut hex = String::with_capacity(16);
    for byte in digest.iter().take(8) {
        hex.push_str(&format!("{byte:02x}"));
    }
    format!("apple-photo/{hex}")
}

impl ApplePhotoAsset {
    /// 转成统一外部图库条目；实际缩略图/原件由桌面端 PhotoKit 通道按 `source_id` 按需拉取。
    pub fn into_quiet_image(self) -> QuietImage {
        let ext = self
            .filename
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_else(|| {
                if self.is_video {
                    "mov".to_string()
                } else {
                    "jpg".to_string()
                }
            });
        QuietImage {
            rel: apple_photo_rel(&self.local_id),
            name: if self.filename.trim().is_empty() {
                format!("iCloud Photos.{ext}")
            } else {
                self.filename
            },
            mtime: self.created_ms,
            size: self.bytes,
            width: self.width,
            height: self.height,
            is_video: self.is_video,
            is_screenshot: self.is_screenshot,
            is_live_photo: self.is_live_photo,
            duration_ms: self.duration_ms,
            favorite: self.is_favorite,
            source_id: self.local_id,
            source_tags: Vec::new(),
            source_folder: String::new(),
        }
    }
}

/// 把 PhotoKit 读出的资产列表组装为统一外部图库（按创建时间倒序，稳定排序）。
pub fn gallery_from_assets(mut assets: Vec<ApplePhotoAsset>) -> QuietGallery {
    assets.sort_by(|a, b| {
        b.created_ms
            .cmp(&a.created_ms)
            .then_with(|| a.filename.to_lowercase().cmp(&b.filename.to_lowercase()))
            .then_with(|| a.local_id.cmp(&b.local_id))
    });
    let images: Vec<QuietImage> = assets.into_iter().map(ApplePhotoAsset::into_quiet_image).collect();
    QuietGallery {
        groups: Vec::new(),
        total_images: images.len(),
        uncategorized: images,
        docs_total: 0,
    }
}

/// 按固定视图筛选条目（保留原顺序）。
pub fn filter_by_view(items: &[QuietImage], view: ApplePhotosView) -> Vec<QuietImage> {
    items
        .iter()
        .filter(|image| view.matches(image))
        .cloned()
        .collect()
}

/// 返回（全部数量, 个人收藏数量），供顶部视图切换显示真实数量。
pub fn view_counts(items: &[QuietImage]) -> (usize, usize) {
    let favorites = items.iter().filter(|image| image.favorite).count();
    (items.len(), favorites)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(id: &str, video: bool, fav: bool, created: i64) -> ApplePhotoAsset {
        ApplePhotoAsset {
            local_id: id.to_string(),
            filename: format!("{id}.{}", if video { "MOV" } else { "HEIC" }),
            width: if video { 1920 } else { 4032 },
            height: if video { 1080 } else { 3024 },
            duration_ms: if video { 12_500 } else { 0 },
            is_video: video,
            is_screenshot: false,
            is_live_photo: false,
            is_favorite: fav,
            created_ms: created,
            bytes: 1024,
        }
    }

    #[test]
    fn permission_maps_all_four_states_to_plans() {
        assert_eq!(PhotoPermission::from_raw(0), PhotoPermission::NotDetermined);
        assert_eq!(PhotoPermission::from_raw(1), PhotoPermission::Restricted);
        assert_eq!(PhotoPermission::from_raw(2), PhotoPermission::Denied);
        assert_eq!(PhotoPermission::from_raw(3), PhotoPermission::Authorized);
        assert_eq!(PhotoPermission::from_raw(4), PhotoPermission::Limited);
        assert_eq!(PhotoPermission::from_raw(99), PhotoPermission::NotDetermined);

        assert_eq!(permission_plan(PhotoPermission::NotDetermined), PermissionPlan::RequestAccess);
        assert_eq!(permission_plan(PhotoPermission::Authorized), PermissionPlan::Browse);
        assert_eq!(permission_plan(PhotoPermission::Limited), PermissionPlan::BrowseLimited);
        assert_eq!(permission_plan(PhotoPermission::Denied), PermissionPlan::OpenSystemSettings);
        assert_eq!(permission_plan(PhotoPermission::Restricted), PermissionPlan::OpenSystemSettings);

        assert!(PhotoPermission::Authorized.can_read());
        assert!(PhotoPermission::Limited.can_read() && PhotoPermission::Limited.is_limited());
        assert!(!PhotoPermission::Denied.can_read() && PhotoPermission::Denied.is_blocked());
        assert!(PhotoPermission::NotDetermined.needs_request());
    }

    #[test]
    fn gallery_keeps_all_photos_and_favorites_view_switches_cleanly() {
        let gallery = gallery_from_assets(vec![
            asset("p1", false, true, 100),
            asset("p2", true, false, 300),
            asset("p3", false, false, 200),
            asset("p4", true, true, 400),
        ]);
        assert_eq!(gallery.total_images, 4);
        assert_eq!(view_counts(&gallery.uncategorized), (4, 2));

        // 创建时间倒序：p4, p2, p3, p1。
        let names: Vec<&str> = gallery.uncategorized.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["p4.MOV", "p2.MOV", "p3.HEIC", "p1.HEIC"]);

        let fav = filter_by_view(&gallery.uncategorized, ApplePhotosView::Favorites);
        assert_eq!(fav.len(), 2);
        assert!(fav.iter().all(|image| image.favorite));
        assert_eq!(fav[0].name, "p4.MOV");
        assert!(fav[0].is_video);
        assert_eq!(fav[0].duration_ms, 12_500);
        assert!(fav[0].is_apple_photo());
        assert!(!fav[0].source_id.is_empty());

        let all = filter_by_view(&gallery.uncategorized, ApplePhotosView::All);
        assert_eq!(all.len(), 4);
        assert_eq!(ApplePhotosView::from_wire("favorites"), ApplePhotosView::Favorites);
        assert_eq!(ApplePhotosView::from_wire("unknown"), ApplePhotosView::All);
        assert_eq!(ApplePhotosView::All.as_str(), "all");
        assert_eq!(ApplePhotosView::Favorites.as_str(), "favorites");
    }

    #[test]
    fn live_photo_flag_passes_through_and_defaults_false_for_legacy_data() {
        let mut live = asset("live1", false, false, 100);
        live.is_live_photo = true;
        let gallery = gallery_from_assets(vec![live, asset("plain", false, false, 50)]);
        let live_image = gallery
            .uncategorized
            .iter()
            .find(|image| image.source_id == "live1")
            .expect("实况照片应进入图库");
        assert!(live_image.is_live_photo);
        assert!(!live_image.is_video);
        let plain = gallery
            .uncategorized
            .iter()
            .find(|image| image.source_id == "plain")
            .expect("普通照片应进入图库");
        assert!(!plain.is_live_photo);

        // 序列化保留新字段；旧缓存缺少该字段时 serde 默认 false。
        let json = serde_json::to_string(live_image).unwrap();
        assert!(json.contains("\"is_live_photo\":true"));
        let legacy: QuietImage =
            serde_json::from_str(r#"{"rel":"a.jpg","name":"a.jpg","mtime":0,"size":1}"#).unwrap();
        assert!(!legacy.is_live_photo);
        let restored: QuietImage = serde_json::from_str(&json).unwrap();
        assert!(restored.is_live_photo);
    }

    #[test]
    fn rel_keys_are_stable_and_filesystem_safe() {
        let rel = apple_photo_rel("UUID/L0/001");
        assert!(rel.starts_with("apple-photo/"));
        assert!(!rel.contains("UUID"));
        assert_eq!(rel.matches('/').count(), 1);
        assert_eq!(rel, apple_photo_rel("UUID/L0/001"));
        assert_ne!(rel, apple_photo_rel("UUID/L0/002"));
    }
}
