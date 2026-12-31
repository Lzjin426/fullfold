//! Fullfold核心库。
//!
//! 不依赖任何界面代码，接口以 `docs/CORE-API.md` 为准。
//! 真相源只有图库目录里的 `item.json` 与原始图片；索引与缩略图随时可删可重建。
//!
//! 网页演示构建（`target_family = "wasm"`）只编译契约类型（`api`）：浏览器里没有
//! 文件系统、SQLite 与系统网络栈，图库读写由调用方的内存后端实现同一套 [`Backend`]。

#![deny(missing_docs)]

mod api;
mod nfkc;
/// 一键「复制给 Agent」引用文本纯函数（桌面端与测试共用）。
pub mod ai_ref;
pub mod chat;
pub mod icon_style;
pub mod color;
pub mod config;
pub mod highlight;
pub mod media_notes;
pub mod net;
pub mod sites;
pub mod storage_usage;
#[cfg(not(target_family = "wasm"))]
pub mod disk_space;
pub mod template;
pub mod thumb_names;
pub mod translate;
#[cfg(not(target_family = "wasm"))]
pub mod telemetry;

pub use api::*;
pub use chat::{ChatArchive, ChatBlock, ChatRound};
pub use icon_style::*;
pub use template::*;

/// 开发版测试样例播种（FULLFOLD_DEV_EDITION=1 编译期启用，正式版完全剔除）。
/// 依赖文件系统与图片编码，浏览器演示（wasm）永不编译。
#[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
pub mod dev_samples;

// 本地批次 9–12 新增（文件系统/进程能力，浏览器演示不编译）：
pub mod apple_photos;
#[cfg(not(target_family = "wasm"))]
pub mod cache;
pub mod external_source;
pub mod external_presets;
pub mod external_registry;
pub mod external_search;
#[cfg(not(target_family = "wasm"))]
pub mod eagle_library;
#[cfg(not(target_family = "wasm"))]
pub mod external_tags;
pub mod quiet_gallery;
pub mod recapture;
#[cfg(not(target_family = "wasm"))]
pub mod quiet_image_size;
pub mod version;
pub mod video;

#[cfg(not(target_family = "wasm"))]
mod article;
#[cfg(not(target_family = "wasm"))]
mod backend;
#[cfg(not(target_family = "wasm"))]
mod capture;
#[cfg(not(target_family = "wasm"))]
mod clip_images;
#[cfg(not(target_family = "wasm"))]
mod index;
#[cfg(not(target_family = "wasm"))]
mod library_txn;
#[cfg(not(target_family = "wasm"))]
mod live_photo;
#[cfg(not(target_family = "wasm"))]
mod meta;
#[cfg(not(target_family = "wasm"))]
mod model;
#[cfg(not(target_family = "wasm"))]
pub mod obsidian_export;
#[cfg(not(target_family = "wasm"))]
pub mod sync_manifest;
#[cfg(not(target_family = "wasm"))]
pub mod sync;
#[cfg(not(target_family = "wasm"))]
pub mod folder_import;
#[cfg(not(target_family = "wasm"))]
pub mod eagle_migration;
#[cfg(not(target_family = "wasm"))]
pub mod library_export;
#[cfg(not(target_family = "wasm"))]
mod zip_store;
#[cfg(not(target_family = "wasm"))]
mod palette;
#[cfg(not(target_family = "wasm"))]
mod quiet_md;
#[cfg(not(target_family = "wasm"))]
mod render;
#[cfg(not(target_family = "wasm"))]
mod snapshot;
#[cfg(not(target_family = "wasm"))]
mod staging;
#[cfg(not(target_family = "wasm"))]
mod thumb;
#[cfg(not(target_family = "wasm"))]
mod util;

#[cfg(not(target_family = "wasm"))]
pub use article::{
    project_public_snapshot_html, project_public_text, quarantine_notice_markdown,
    quarantine_notice_text, quiet_defuse_callout, quiet_sanitize_annotation, PublicText,
    sanitize_public_snapshot_html, sanitize_public_text,
};
#[cfg(not(target_family = "wasm"))]
pub use backend::Fullfold;
#[cfg(not(target_family = "wasm"))]
pub use model::item_dir_is_article_cover;
#[cfg(not(target_family = "wasm"))]
pub use util::staging_dir;

/// 解析库元数据目录：优先 `.fullfold`，若存在旧 `.tuxia` 则无缝向后兼容，新库默认 `.fullfold`。
///
/// 纯路径推导、不触碰磁盘内容，网页演示与桌面端共用同一套路径契约。
pub fn meta_dir(root: &std::path::Path) -> std::path::PathBuf {
    let modern = root.join(".fullfold");
    if modern.exists() {
        return modern;
    }
    let legacy = root.join(".tuxia");
    if legacy.exists() {
        return legacy;
    }
    modern
}

/// 下载图片直链（「粘贴图片链接」导入用）：返回原始字节与规范扩展名。
/// 只接受 http/https，限额与防盗链头与浏览器剪藏共用同一条下载路径。
#[cfg(not(target_family = "wasm"))]
pub fn fetch_remote_image(url: &str) -> std::result::Result<(Vec<u8>, String), String> {
    capture::download_image(url, None).map(|image| (image.bytes, image.ext.to_string()))
}
