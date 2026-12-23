//! 阅读器未提交批注草稿存储、复制格式化与轻量提示原语。
//!
//! 草稿按 `(library_root, article_id, highlight_id)` 隔离保存在内存中：
//! - 失焦、按 Esc 收起、切标注、切文章、切纯净↔快照或切资料库时保留草稿，不静默落盘、不跨库/跨文串扰；
//! - 仅显式按 Enter 或点「保存」时落盘并清除对应草稿；
//! - 点「取消」时只丢弃当前选段草稿，绝不改写已保存批注。

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::palette::Palette;

use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct AnnotationDraftKey {
    pub library_root: PathBuf,
    pub article_id: ItemId,
    pub highlight_id: String,
}

/// 跨文章、跨资料库隔离的未提交批注草稿表（驻留 `AppView`，随应用生命周期存在）。
#[derive(Clone, Debug, Default)]
pub(crate) struct AnnotationDraftStore {
    entries: HashMap<AnnotationDraftKey, String>,
}

impl AnnotationDraftStore {
    fn key(library_root: &Path, article_id: &str, highlight_id: &str) -> AnnotationDraftKey {
        AnnotationDraftKey {
            library_root: library_root.to_path_buf(),
            article_id: article_id.to_string(),
            highlight_id: highlight_id.to_string(),
        }
    }

    /// 写入或清除草稿：若去空白后与已保存批注一致，直接移除草稿条目。
    pub(crate) fn set(
        &mut self,
        library_root: &Path,
        article_id: &str,
        highlight_id: &str,
        draft: String,
        saved_note: &str,
    ) {
        let key = Self::key(library_root, article_id, highlight_id);
        if draft.trim() == saved_note.trim() {
            self.entries.remove(&key);
        } else {
            self.entries.insert(key, draft);
        }
    }

    pub(crate) fn get(&self, library_root: &Path, article_id: &str, highlight_id: &str) -> Option<&str> {
        self.entries
            .get(&Self::key(library_root, article_id, highlight_id))
            .map(String::as_str)
    }

    pub(crate) fn remove(&mut self, library_root: &Path, article_id: &str, highlight_id: &str) -> bool {
        self.entries
            .remove(&Self::key(library_root, article_id, highlight_id))
            .is_some()
    }

    /// 是否存在未提交批注草稿（含「清空已保存批注但尚未提交」的空串草稿）。
    pub(crate) fn has_drafts(&self) -> bool {
        !self.entries.is_empty()
    }

    /// 未提交批注草稿条数（退出确认层展示真实数量）。
    pub(crate) fn draft_count(&self) -> usize {
        self.entries.len()
    }

    /// 用户明确选择「放弃草稿并退出」：清空全部未提交批注草稿，返回清掉的条数。
    pub(crate) fn clear_all(&mut self) -> usize {
        let count = self.entries.len();
        self.entries.clear();
        count
    }

    /// 解析某条标注的当前生效文本：`(文本, 是否为未提交草稿)`。
    pub(crate) fn resolve_with_live<'a>(
        &'a self,
        library_root: &Path,
        article_id: &str,
        hl: &'a Highlight,
        live_edit: Option<(&str, &'a str)>,
    ) -> (&'a str, bool) {
        if let Some((live_id, live_text)) = live_edit {
            if live_id == hl.id {
                return if live_text.trim() != hl.note.trim() {
                    (live_text, true)
                } else {
                    (hl.note.as_str(), false)
                };
            }
        }
        if let Some(draft) = self.get(library_root, article_id, &hl.id) {
            if draft.trim() != hl.note.trim() {
                return (draft, true);
            }
        }
        (hl.note.as_str(), false)
    }

    /// 统计指定文章当前仍存在的标注中有多少条处于未提交草稿态。
    pub(crate) fn count_for_article(
        &self,
        library_root: &Path,
        article_id: &str,
        highlights: &[Highlight],
        live_edit: Option<(&str, &str)>,
    ) -> usize {
        highlights
            .iter()
            .filter(|hl| self.resolve_with_live(library_root, article_id, hl, live_edit).1)
            .count()
    }
}

/// 复制整篇文章标注时的纯输出结构（便于无剪贴板单测）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CopiedAnnotations {
    pub markdown: String,
    pub total: usize,
    pub draft_count: usize,
}

/// 按当前文章范围格式化全部标注 Markdown，合并未提交草稿并统计草稿数量。
pub(crate) fn format_highlights_markdown<'a>(
    title: &str,
    source_url: Option<&str>,
    highlights: &'a [Highlight],
    resolve: impl Fn(&'a Highlight) -> (&'a str, bool),
) -> CopiedAnnotations {
    let mut out = crate::i18n::tf("# {} · 高亮标注\n\n", &[("0", title.to_string())]);
    if let Some(url) = source_url {
        out.push_str(&crate::i18n::tf("> 原文：{url}\n\n", &[("url", url.to_string())]));
    }
    let mut draft_count = 0usize;
    for hl in highlights {
        let (note, is_draft) = resolve(hl);
        if is_draft {
            draft_count += 1;
        }
        out.push_str(&format!("> {}\n", hl.quote.replace('\n', "\n> ")));
        let trimmed = note.trim();
        if !trimmed.is_empty() {
            out.push_str(&crate::i18n::tf("\n批注：{}\n", &[("0", trimmed.to_string())]));
        }
        out.push('\n');
    }
    CopiedAnnotations {
        markdown: out,
        total: highlights.len(),
        draft_count,
    }
}

/// 标注复制成功后的轻提示文案（含具体草稿数）。
pub(crate) fn copy_annotations_notice(total: usize, draft_count: usize) -> String {
    if draft_count > 0 {
        crate::i18n::tf(
            "已复制 {n} 条标注，含 {m} 条草稿",
            &[("n", total.to_string()), ("m", draft_count.to_string())],
        )
    } else {
        crate::i18n::tf("已复制 {n} 条标注", &[("n", total.to_string())])
    }
}

/// 正文划词复制：仅当选区与存在未提交草稿的标注重叠时，把所选范围内的草稿附在末尾。
pub(crate) fn format_scoped_selection_copy<'a>(
    selected_text: &str,
    selected_range: Range<usize>,
    highlights: &'a [Highlight],
    resolve: impl Fn(&'a Highlight) -> (&'a str, bool),
) -> (String, usize) {
    if selected_range.start >= selected_range.end {
        return (selected_text.to_string(), 0);
    }
    let mut blocks = Vec::new();
    let mut draft_count = 0usize;
    for hl in highlights {
        if hl.start >= hl.end || hl.start >= selected_range.end || hl.end <= selected_range.start {
            continue;
        }
        let (note, is_draft) = resolve(hl);
        if !is_draft {
            continue;
        }
        draft_count += 1;
        let mut block = format!("> {}", hl.quote.replace('\n', "\n> "));
        let trimmed = note.trim();
        if !trimmed.is_empty() {
            block.push('\n');
            block.push_str(&crate::i18n::tf("批注：{}", &[("0", trimmed.to_string())]));
        }
        blocks.push(block);
    }
    if draft_count == 0 {
        return (selected_text.to_string(), 0);
    }
    (format!("{selected_text}\n\n{}", blocks.join("\n\n")), draft_count)
}

/// 单条标注复制：若存在未提交草稿则一并附带并计数。
pub(crate) fn format_single_highlight_copy(
    quote: &str,
    effective_note: &str,
    is_draft: bool,
) -> (String, usize) {
    if !is_draft {
        return (quote.to_string(), 0);
    }
    let trimmed = effective_note.trim();
    if trimmed.is_empty() {
        (quote.to_string(), 1)
    } else {
        (
            format!("{quote}\n{}", crate::i18n::tf("批注：{}", &[("0", trimmed.to_string())])),
            1,
        )
    }
}

/// 以视图快照解析生效批注：优先当前正在编辑的实时文本，其次未提交草稿；
/// 无草稿差异返回 `None`，调用方沿用已保存批注。
pub(crate) fn resolve_draft_text(
    store: &AnnotationDraftStore,
    library_root: &Path,
    article_id: &str,
    view: &AnnotationView,
    live_edit: Option<(&str, &str)>,
) -> Option<(String, bool)> {
    if let Some((live_id, live_text)) = live_edit {
        if live_id == view.id {
            return Some((live_text.to_string(), live_text.trim() != view.note.trim()));
        }
    }
    store
        .get(library_root, article_id, &view.id)
        .filter(|draft| draft.trim() != view.note.trim())
        .map(|draft| (draft.to_string(), true))
}

/// 轻克制中性灰「草稿」徽章（用于边注卡、轻预览与底部标注卡片条）。
pub(crate) fn draft_badge(p: &Palette) -> Div {
    div()
        .h(px(16.))
        .px(px(5.))
        .rounded(px(4.))
        .bg(p.hover)
        .flex()
        .items_center()
        .flex_shrink_0()
        .text_size(px(10.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.text_secondary)
        .child(crate::i18n::t("草稿"))
}

/// 已保存批注被草稿清空但尚未提交时的占位提示。
pub(crate) fn draft_cleared_label() -> &'static str {
    crate::i18n::t("（草稿已清空，未保存）")
}

impl AppView {
    pub(crate) fn current_library_root(&self) -> PathBuf {
        self.lib.as_ref().map(|l| l.root.clone()).unwrap_or_default()
    }

    /// 读取当前展示文章中指定标注的未提交草稿（过渡期以 `displayed_item_id` 为准）。
    pub(crate) fn current_annotation_draft(&self, hl_id: &str) -> Option<&str> {
        let article_id = self.clip_reader.as_ref()?.displayed_item_id()?;
        let root = self.current_library_root();
        self.annotation_drafts.get(&root, article_id, hl_id)
    }

    /// 当前正在编辑且未取消的批注输入框快照 `(hl_id, text)`。
    pub(crate) fn active_editing_note_snapshot(&self, cx: &Context<Self>) -> Option<(String, String)> {
        let clip = self.clip_reader.as_ref()?;
        if clip.hl_note_cancel {
            return None;
        }
        let (hl_id, input, _) = clip.editing_hl.as_ref()?;
        Some((hl_id.clone(), input.read(cx).value().to_string()))
    }

    /// 解析当前展示文章中某条标注的生效批注 `(文本, 是否草稿)`（未含实时输入）。
    pub(crate) fn stored_annotation_note<'a>(
        &'a self,
        article_id: &str,
        hl_id: &str,
        saved_note: &'a str,
    ) -> (&'a str, bool) {
        let root = self.current_library_root();
        if let Some(draft) = self.annotation_drafts.get(&root, article_id, hl_id) {
            if draft.trim() != saved_note.trim() {
                return (draft, true);
            }
        }
        (saved_note, false)
    }

    /// 输入中实时同步未提交草稿（仅当输入框仍归属当前编辑标注且未被取消时生效）。
    pub(crate) fn update_annotation_draft_live(
        &mut self,
        hl_id: &str,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let target = {
            let Some(clip) = self.clip_reader.as_ref() else {
                return;
            };
            if clip.hl_note_cancel {
                return;
            }
            let matches = clip
                .editing_hl
                .as_ref()
                .is_some_and(|(eid, _, _)| eid == hl_id);
            if !matches {
                return;
            }
            clip.item.as_ref().and_then(|item| {
                item.highlights
                    .iter()
                    .find(|h| h.id == hl_id)
                    .map(|h| (item.id.clone(), h.note.clone()))
            })
        };
        let Some((article_id, saved_note)) = target else {
            return;
        };
        let root = self.current_library_root();
        self.annotation_drafts
            .set(&root, &article_id, hl_id, text, &saved_note);
        cx.notify();
    }

    /// 失焦时把当前输入暂存为未提交草稿并收起编辑框，绝不落盘。
    pub(crate) fn stash_annotation_draft_for(
        &mut self,
        hl_id: &str,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let target = {
            let Some(clip) = &mut self.clip_reader else {
                return;
            };
            if std::mem::take(&mut clip.hl_note_cancel) {
                clip.editing_hl = None;
                cx.notify();
                return;
            }
            let matches = clip
                .editing_hl
                .as_ref()
                .is_some_and(|(eid, _, _)| eid == hl_id);
            if !matches {
                return;
            }
            clip.editing_hl = None;
            clip.item.as_ref().and_then(|item| {
                item.highlights
                    .iter()
                    .find(|h| h.id == hl_id)
                    .map(|h| (item.id.clone(), h.note.clone()))
            })
        };
        if let Some((article_id, saved_note)) = target {
            let root = self.current_library_root();
            self.annotation_drafts
                .set(&root, &article_id, hl_id, text, &saved_note);
        }
        cx.notify();
    }

    /// 切标注/切文章/切视图/切库前暂存当前活跃批注输入为未提交草稿。
    pub(crate) fn stash_active_annotation_draft(&mut self, cx: &mut Context<Self>) {
        let Some((hl_id, text)) = self.active_editing_note_snapshot(cx) else {
            if let Some(clip) = &mut self.clip_reader {
                clip.editing_hl = None;
            }
            return;
        };
        self.stash_annotation_draft_for(&hl_id, text, cx);
    }

    /// 退出/关窗闸门前把当前活跃编辑框内容同步进草稿表（不关闭编辑框，取消退出仍可继续输入）。
    pub(crate) fn sync_active_annotation_draft(&mut self, cx: &mut Context<Self>) {
        let Some((hl_id, text)) = self.active_editing_note_snapshot(cx) else {
            return;
        };
        self.update_annotation_draft_live(&hl_id, text, cx);
    }

    /// 清除当前库指定文章下某条标注的未提交草稿。
    pub(crate) fn remove_annotation_draft(&mut self, article_id: &str, hl_id: &str) {
        let root = self.current_library_root();
        self.annotation_drafts.remove(&root, article_id, hl_id);
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/ui_reader_draft_tests.rs"]
mod tests;
