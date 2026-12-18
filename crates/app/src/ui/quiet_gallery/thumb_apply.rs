//! 缩略图 / 取消 / 失败结果落到缓存后重绘并推进队列。

use super::*;

impl AppView {
/// 缩略图到达 / 失败后重绘，并把排队请求补进空出的后台槽位。
pub(crate) fn apply_quiet_thumb(
    &mut self,
    source: PathBuf,
    px: u32,
    generation: u64,
    path: std::result::Result<PathBuf, String>,
    cx: &mut Context<Self>,
) {
    if !self.quiet.thumbs.accept_result(&source, px, generation) {
        return;
    }
    let source_for_compare = source.clone();
    let key = (source, px);
    if self.quiet.thumbs.entries.contains_key(&key) {
        // 按需预览成功已回填同一张图：忽略更晚的本地缩略图结果，避免占位回退或路径来回切换。
        self.sync_compare_quiet_thumb(&source_for_compare, cx);
        self.quiet.thumbs.pump(&self.bg);
        return;
    }
    let is_apple = crate::platform::apple_photos::source_local_id(&source_for_compare).is_some();
    match path {
        Ok(p) => {
            self.interaction.compare_drag_preview.apply_thumbnail(&source_for_compare, &p);
            self.quiet.thumbs.insert(key, p);
            if is_apple
                && let Some(local_id) = crate::platform::apple_photos::source_local_id(&source_for_compare)
            {
                self.quiet
                    .apple
                    .auto
                    .mark_success(&crate::state::apple_auto::AppleAutoKey::new(local_id, px));
            }
        }
        Err(message) => {
            use crate::platform::apple_photos::{ThumbErrorKind, classify_thumb_error};
            let kind = classify_thumb_error(&message);
            if is_apple {
                let now_ms = self.apple_auto_now_ms();
                crate::state::apple_auto_flow::apply_local_apple_thumb_error(
                    &mut self.quiet.thumbs,
                    &mut self.quiet.apple.auto,
                    &source_for_compare,
                    px,
                    &message,
                    now_ms,
                );
            } else {
                match kind {
                    ThumbErrorKind::CloudOnly => self.quiet.thumbs.mark_cloud(key),
                    ThumbErrorKind::Canceled | ThumbErrorKind::Busy => {}
                    ThumbErrorKind::Timeout
                    | ThumbErrorKind::InvalidData
                    | ThumbErrorKind::Permanent => {
                        self.quiet.thumbs.mark_failed(key);
                    }
                }
            }
        }
    }
    self.sync_compare_quiet_thumb(&source_for_compare, cx);
    self.quiet.thumbs.pump(&self.bg);
    if let Some(delay) = self.apple_auto_pump(cx) {
        self.apple_auto_schedule_retry(delay, cx);
    }
    cx.notify();
}
}
