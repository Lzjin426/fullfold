//! 反馈模块的宿主适配：本地追踪存储路径与图片静态预览。

use std::path::PathBuf;

use super::FeedbackStore;

/// 本地 `feedback.json` 路径；开发版/正式版随各自配置目录隔离。
pub(crate) fn store_path() -> Option<PathBuf> {
    crate::settings::config_dir().map(|dir| FeedbackStore::store_path(&dir))
}

/// 读取本机保存的 Issue 编号列表；缺失或损坏安静回退为空。
pub(crate) fn load_store() -> FeedbackStore {
    store_path()
        .map(|path| FeedbackStore::load(&path))
        .unwrap_or_default()
}

/// 保存本机 Issue 编号列表（存储失败不影响主流程）。
pub(crate) fn save_store(store: &FeedbackStore) {
    if let Some(path) = store_path() {
        let _ = store.save(&path);
    }
}

/// 把图片字节解码为有界静态 PNG 预览（缩到 480×360 内，避免直连动图原件）。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn preview_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let decoded = image::load_from_memory(bytes).ok()?;
    let thumbnail = decoded.thumbnail(480, 360);
    let mut cursor = std::io::Cursor::new(Vec::new());
    thumbnail.write_to(&mut cursor, image::ImageFormat::Png).ok()?;
    Some(cursor.into_inner())
}

#[cfg(target_family = "wasm")]
pub(crate) fn preview_png(_bytes: &[u8]) -> Option<Vec<u8>> {
    None
}
