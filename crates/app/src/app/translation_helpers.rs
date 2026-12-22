//! 翻译功能的纯逻辑辅助（可单测，不触碰 GPUI 状态机）。

use std::collections::HashMap;

use fullfold_core::translate::{
    append_bilingual_markdown, ArticleBlock, TranslationMode, TranslationSettings,
};

use crate::state::translation::{ReaderTranslationState, TranslationStatus};

/// 设置页切换引擎/预设/目标语言后重载当前文章缓存：只读本地缓存，保持 Idle，
/// 绝不设置 `pending_auto_start` 或自动发起网络请求（只有显式点译/开启自动翻译才请求）。
pub(crate) fn reset_reader_for_settings(
    tr: &mut ReaderTranslationState,
    settings: &TranslationSettings,
) {
    tr.cancel_in_flight();
    tr.request_id = tr.request_id.wrapping_add(1);
    tr.translations.clear();
    tr.failed.clear();
    tr.retry_block_id = None;
    tr.has_any = false;
    tr.target_lang = settings.target_lang_code();
    tr.engine_key = settings.engine_key();
    tr.pending_auto_start = false;
    tr.retranslating = false;
    tr.done_batches = 0;
    tr.total_batches = 0;
    tr.visible_items = None;
    tr.status = TranslationStatus::LoadingCache;
}

/// 清空当前阅读器的翻译内存态：取消在飞任务、作废旧回包、复位进度与视口。
pub(crate) fn clear_reader_translation(tr: &mut ReaderTranslationState) {
    tr.cancel_in_flight();
    tr.request_id = tr.request_id.wrapping_add(1);
    tr.translations.clear();
    tr.failed.clear();
    tr.retry_block_id = None;
    tr.has_any = false;
    tr.pending_auto_start = false;
    tr.retranslating = false;
    tr.done_batches = 0;
    tr.total_batches = 0;
    tr.visible_items = None;
    tr.status = TranslationStatus::Idle;
}

/// 单块重试只请求被点击的那一个可译块（其它失败块不动）。
pub(crate) fn retry_request_blocks(
    blocks: &[ArticleBlock],
    block_id: &str,
) -> Option<Vec<ArticleBlock>> {
    blocks
        .iter()
        .find(|b| b.id == block_id && b.translatable)
        .map(|b| vec![b.clone()])
}

/// 把译文存入已有批注：不覆盖原批注，以换行分隔追加；重复译文不重复追加。
pub(crate) fn append_note_text(existing: &str, translation: &str) -> String {
    let incoming = translation.trim();
    if incoming.is_empty() {
        return existing.to_string();
    }
    let base = existing.trim_end();
    if base.is_empty() {
        return incoming.to_string();
    }
    if base.lines().any(|line| line.trim() == incoming) {
        return existing.to_string();
    }
    format!("{base}\n{incoming}")
}

/// 按导出开关生成双语 Markdown：关闭或当前文章无译文时保持原文逐字节不变。
pub(crate) fn export_markdown_maybe_bilingual(
    markdown: &str,
    enabled: bool,
    blocks: &[ArticleBlock],
    translations: &HashMap<String, String>,
) -> String {
    if !enabled || translations.is_empty() {
        return markdown.to_string();
    }
    append_bilingual_markdown(markdown, blocks, translations, TranslationMode::Bilingual)
}

/// 生成「双语显示块 + 可点击批注定位」一致的目标块 ID（仅译文模式点击批注定位用）。
pub(crate) fn translated_block_id_in_display(display: &str, display_range: std::ops::Range<usize>) -> Option<String> {
    if display_range.start >= display_range.end || display_range.end > display.len() {
        return None;
    }
    let slice = display.get(display_range)?;
    let marker = "<!--ff-tr:";
    let at = slice.find(marker)?;
    let rest = &slice[at + marker.len()..];
    let colon = rest.find(':')?;
    let id = &rest[..colon];
    (!id.is_empty()).then(|| id.to_string())
}
