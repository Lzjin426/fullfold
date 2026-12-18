//! 恢复回收站配图失败后的状态复核与准确提示（仅当前会话，绑定当前文章/请求）。
//!
//! 恢复本身已成功但补出处写盘失败时，核心返回错误但条目已离开回收站；直接提示
//! “恢复失败”会误导，直接提示成功又会掩盖缺出处。这里在错误后重查配图状态：
//! `InGalleryUnlinked` 提示已恢复但出处待补记并保留原地补记入口；`InGallery` 才报
//! 恢复成功；其余情况（仍在回收站等）才报真正失败。

use crate::api::ArticleImageState;
use crate::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingRestoreFeedback {
    pub(crate) key: String,
    pub(crate) item_id: ItemId,
    pub(crate) error: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RestoreOutcomeNotice {
    RestoredSourcePending,
    Restored,
    Failed,
}

pub(crate) fn classify_restore_failure_state(
    state: Option<&ArticleImageState>,
) -> RestoreOutcomeNotice {
    match state {
        Some(ArticleImageState::InGalleryUnlinked { .. }) => {
            RestoreOutcomeNotice::RestoredSourcePending
        }
        Some(ArticleImageState::InGallery { .. }) => RestoreOutcomeNotice::Restored,
        _ => RestoreOutcomeNotice::Failed,
    }
}

impl AppView {
    pub(crate) fn handle_article_image_restore_failed(
        &mut self,
        article_id: ItemId,
        key: String,
        item_id: ItemId,
        error: String,
        cx: &mut Context<Self>,
    ) {
        let dests = self
            .clip_reader
            .as_ref()
            .filter(|clip| clip.id == article_id)
            .map(|clip| {
                if clip.image_adopt.dests.is_empty() {
                    clip.item
                        .as_ref()
                        .map(|item| {
                            crate::image_adopt::article_image_dests(
                                item,
                                clip.markdown.as_deref(),
                            )
                        })
                        .unwrap_or_default()
                } else {
                    clip.image_adopt.dests.clone()
                }
            })
            .unwrap_or_default();
        if self.fake_backend
            || cfg!(target_family = "wasm")
            || dests.is_empty()
            || !self.clip_shows_item(&article_id)
        {
            self.notify_important(
                "adopt-image",
                crate::i18n::t("恢复图库图片失败"),
                crate::error_copy::humanize(&error),
                true,
                None,
            );
            cx.notify();
            return;
        }
        self.request_article_image_statuses(article_id, dests, cx);
        if let Some(clip) = &mut self.clip_reader {
            clip.image_adopt.restore_feedback = Some(PendingRestoreFeedback {
                key,
                item_id,
                error,
            });
        }
        cx.notify();
    }

    pub(crate) fn resolve_restore_feedback_after_statuses(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        let Some(feedback) = self
            .clip_reader
            .as_mut()
            .and_then(|clip| clip.image_adopt.restore_feedback.take())
        else {
            return;
        };
        let state = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.image_adopt.statuses.get(&feedback.key))
            .cloned();
        match classify_restore_failure_state(state.as_ref()) {
            RestoreOutcomeNotice::RestoredSourcePending => {
                self.notify_important(
                    "adopt-image",
                    crate::i18n::t("图片已恢复，出处待补记"),
                    crate::i18n::t("已保留恢复结果，可点击「补记出处」原地重试。"),
                    false,
                    None,
                );
            }
            RestoreOutcomeNotice::Restored => {
                self.clip_images.sources.remove(&feedback.item_id);
                self.show_notice(crate::i18n::t("已恢复图库图片").to_string());
            }
            RestoreOutcomeNotice::Failed => {
                self.notify_important(
                    "adopt-image",
                    crate::i18n::t("恢复图库图片失败"),
                    crate::error_copy::humanize(&feedback.error),
                    true,
                    None,
                );
            }
        }
        cx.notify();
    }
}
