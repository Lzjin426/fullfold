//! 反馈模块的宿主适配：本地追踪存储路径、诊断日志收集与截图静态预览。

use std::path::PathBuf;

use super::{FeedbackStore, MAX_DIAGNOSTICS_BYTES, MAX_LOG_LINES, redact_and_tail_logs};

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

/// 把截图字节解码为有界静态 PNG 预览（缩到 480×360 内，避免直连动图原件）。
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

/// 收集并脱敏最近日志尾部；仅读取日志文件，绝不读取图库或剪藏内容。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn collect_redacted_logs() -> String {
    use std::io::{Read, Seek, SeekFrom};

    const READ_TAIL_BYTES: u64 = 512 * 1024;
    let path = crate::logging::log_dir().join("fullfold.log");
    let Ok(mut file) = std::fs::File::open(&path) else {
        return String::new();
    };
    let Ok(len) = file.metadata().map(|meta| meta.len()) else {
        return String::new();
    };
    let start = len.saturating_sub(READ_TAIL_BYTES);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    // 从文件中段开始时丢掉第一条被截断的行。
    let text = if start > 0 {
        text.split_once('\n').map(|(_, rest)| rest).unwrap_or(&text)
    } else {
        &text
    };
    redact_and_tail_logs(text, MAX_DIAGNOSTICS_BYTES, MAX_LOG_LINES)
}

#[cfg(target_family = "wasm")]
pub(crate) fn collect_redacted_logs() -> String {
    String::new()
}
