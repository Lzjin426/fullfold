//! 翻译功能的纯逻辑辅助（可单测，不触碰 GPUI 状态机）。

use std::collections::HashMap;

use fullfold_core::translate::{
    append_bilingual_markdown, record_matches_source, ArticleBlock, TranslationMode,
    TranslationRecord, TranslationSettings, TITLE_BLOCK_ID,
};

use crate::state::translation::{ReaderTranslationState, TranslationStatus};
use crate::ui::reader_pane::IndentMap;

/// 翻译失败的人话原因分类（不直接暴露上游响应片段）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TranslationFailureKind {
    Busy,
    Auth,
    Config,
    Unavailable,
}

/// 把底层翻译错误归类为简短人话原因，供顶部状态/hover 提示展示。
pub(crate) fn translation_failure_kind(error: &str) -> TranslationFailureKind {
    let lower = error.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
    if has(&["配置缺失", "尚未配置", "为空", "config"]) {
        return TranslationFailureKind::Config;
    }
    if has(&["鉴权", "401", "403", "unauthorized", "forbidden"]) {
        return TranslationFailureKind::Auth;
    }
    if has(&[
        "429", "500", "502", "503", "504", "timeout", "timed out", "超时", "网络错误",
        "server error", "too many requests", "繁忙",
    ]) {
        return TranslationFailureKind::Busy;
    }
    TranslationFailureKind::Unavailable
}

/// 简短人话原因文案（不改变正文排版，仅用于顶部状态/悬停提示）。
pub(crate) fn friendly_translation_failure(error: &str) -> String {
    match translation_failure_kind(error) {
        TranslationFailureKind::Busy => crate::i18n::t("翻译服务暂时繁忙，稍后重试"),
        TranslationFailureKind::Auth => crate::i18n::t("翻译服务鉴权失败，请检查 API Key"),
        TranslationFailureKind::Config => crate::i18n::t("翻译服务配置不完整，请先完成设置"),
        TranslationFailureKind::Unavailable => crate::i18n::t("翻译暂时不可用，稍后重试"),
    }
    .to_string()
}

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
    tr.title_failed = None;
    tr.retry_block_id = None;
    tr.rebuild_scheduled = false;
    tr.rebuild_token = tr.rebuild_token.wrapping_add(1);
    tr.has_any = false;
    tr.target_lang = settings.target_lang_code();
    tr.engine_key = settings.engine_key();
    tr.pending_auto_start = false;
    tr.retranslating = false;
    tr.done_batches = 0;
    tr.total_batches = 0;
    tr.visible_items = None;
    tr.pending_scroll = None;
    tr.status = TranslationStatus::LoadingCache;
}

/// 清空当前阅读器的翻译内存态：取消在飞任务、作废旧回包、复位进度与视口。
pub(crate) fn clear_reader_translation(tr: &mut ReaderTranslationState) {
    tr.cancel_in_flight();
    tr.request_id = tr.request_id.wrapping_add(1);
    tr.translations.clear();
    tr.failed.clear();
    tr.title_failed = None;
    tr.retry_block_id = None;
    tr.rebuild_scheduled = false;
    tr.rebuild_token = tr.rebuild_token.wrapping_add(1);
    tr.display_spans_cache = None;
    tr.has_any = false;
    tr.pending_auto_start = false;
    tr.retranslating = false;
    tr.done_batches = 0;
    tr.total_batches = 0;
    tr.visible_items = None;
    tr.pending_scroll = None;
    tr.status = TranslationStatus::Idle;
}

/// 单块/单元重试只请求被点击的那一个可译单元（其它失败项不动）。
pub(crate) fn retry_request_blocks(
    blocks: &[ArticleBlock],
    unit_id: &str,
) -> Option<Vec<ArticleBlock>> {
    for block in blocks {
        if let Some(unit) = block
            .units
            .iter()
            .find(|u| u.id == unit_id && u.translatable)
        {
            let mut retry_block = block.clone();
            retry_block.units = vec![unit.clone()];
            retry_block.translatable = true;
            return Some(vec![retry_block]);
        }
        // 兼容旧数据/仅块模型：没有单元的段落块按块 ID 重试。
        if block.units.is_empty() && block.id == unit_id && block.translatable {
            return Some(vec![block.clone()]);
        }
    }
    None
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

/// 过滤本地缓存加载结果：只接受当前 schema 且 source_hash 与当前单元/标题源文本一致的行。
/// 返回 `(接受条目, 是否含标题译文)`；旧版/失配行静默忽略并按缺失重译，不修改旧缓存文件本身。
pub(crate) fn accept_loaded_translation_rows(
    blocks: &[ArticleBlock],
    title: &str,
    rows: Vec<TranslationRecord>,
) -> (HashMap<String, String>, bool) {
    let mut accepted = HashMap::new();
    let mut had_title = false;
    for row in rows {
        let text = row.translated_text;
        if text.trim().is_empty() {
            continue;
        }
        if row.item_kind == "title" || row.item_id == TITLE_BLOCK_ID {
            if record_matches_source(&row.source_hash, title.trim()) {
                accepted.insert(TITLE_BLOCK_ID.to_string(), text);
                had_title = true;
            }
        } else if let Some(unit) = blocks
            .iter()
            .flat_map(|b| b.units.iter())
            .find(|u| u.id == row.item_id && u.translatable)
        {
            if record_matches_source(&row.source_hash, &unit.source) {
                accepted.insert(row.item_id, text);
            }
        }
    }
    (accepted, had_title)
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

// ---------- 译文展示重建滚动锚 ----------

/// 展示列表滚动锚（顶层块下标 + 块内像素偏移）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollAnchor {
    pub item_ix: usize,
    pub offset_in_item: f32,
}

/// 原文 Markdown 稳定字节锚（换算自旧展示列表的滚动锚）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SourceByteAnchor {
    pub offset: usize,
    /// 旧锚是否来自译文/领首等辅助块：新展示优先匹配同点辅助块（如失败→成功 marker）。
    pub prefer_collapsed_match: bool,
}

/// 新展示 Markdown 上的恢复目标。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DisplayScrollTarget {
    pub item_ix: usize,
    pub offset_in_item: f32,
    pub block_count: usize,
}

/// 译文 marker 替换短行时的块内偏移上限，避免长段偏移落到 marker 之后。
const MARKER_OFFSET_CLAMP: f32 = 32.0;

fn is_translation_marker_block(display_markdown: &str, span: std::ops::Range<usize>) -> bool {
    display_markdown
        .get(span)
        .map(str::trim_start)
        .is_some_and(|text| {
            text.starts_with("<!--ff-tr:") || text.starts_with("<!--ff-tr-err:")
        })
}

fn floor_char_boundary(text: &str, mut at: usize) -> usize {
    let mut at = at.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// 与 TextView 顶层块一一对应的 mdast 块字节区间（GFM + 数学构造，与目录/可见块同源）。
pub(crate) fn top_level_block_spans(markdown: &str) -> Vec<std::ops::Range<usize>> {
    if markdown.trim().is_empty() {
        return Vec::new();
    }
    use gpui_kit::component::text::markdown_ast::Node;
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        markdown::to_mdast(markdown, &options)
    }))
    .ok()
    .and_then(|result| result.ok());
    let Some(Node::Root(root)) = parsed else {
        return Vec::new();
    };
    root.children
        .iter()
        .filter_map(|node| {
            let position = node.position()?;
            let start = position.start.offset.min(markdown.len());
            let end = position.end.offset.min(markdown.len());
            Some(start..end.max(start))
        })
        .collect()
}

/// 记录旧展示滚动位置并换算成原文稳定字节锚；空文档/无块返回 `None`。
pub(crate) fn source_anchor_from_display_scroll(
    display_markdown: &str,
    indent_map: &IndentMap,
    scroll: ScrollAnchor,
    item_height_px: Option<f32>,
) -> Option<SourceByteAnchor> {
    let spans = top_level_block_spans(display_markdown);
    source_anchor_from_display_scroll_with_spans(
        display_markdown,
        &spans,
        indent_map,
        scroll,
        item_height_px,
    )
}

/// 与 [`source_anchor_from_display_scroll`] 同源，但复用调用方缓存好的顶层块区间，
/// 避免每批译文到达都全量 mdast 解析旧展示串。
pub(crate) fn source_anchor_from_display_scroll_with_spans(
    display_markdown: &str,
    spans: &[std::ops::Range<usize>],
    indent_map: &IndentMap,
    scroll: ScrollAnchor,
    item_height_px: Option<f32>,
) -> Option<SourceByteAnchor> {
    let span = spans.get(scroll.item_ix)?.clone();
    let source_span = indent_map.to_source(span.clone());
    let prefer_collapsed_match = is_translation_marker_block(display_markdown, span.clone())
        || source_span.start == source_span.end;
    let fraction = match item_height_px {
        Some(height)
            if height.is_finite()
                && height > 0.0
                && scroll.offset_in_item.is_finite() =>
        {
            (scroll.offset_in_item.max(0.0) / height).clamp(0.0, 1.0)
        }
        _ => 0.0,
    };
    let span_len = span.end.saturating_sub(span.start);
    let at = span.start + (span_len as f32 * fraction).round() as usize;
    let at = floor_char_boundary(display_markdown, at.min(span.end));
    let source = indent_map.to_source(at..at);
    Some(SourceByteAnchor {
        offset: source.start,
        prefer_collapsed_match,
    })
}

/// 把原文字节锚映射到新展示 Markdown 的顶层块下标；无法解析时返回 `None`。
pub(crate) fn resolve_display_scroll_target(
    display_markdown: &str,
    indent_map: &IndentMap,
    anchor: SourceByteAnchor,
    preferred_offset_in_item: f32,
) -> Option<DisplayScrollTarget> {
    let spans = top_level_block_spans(display_markdown);
    resolve_display_scroll_target_with_spans(
        display_markdown,
        &spans,
        indent_map,
        anchor,
        preferred_offset_in_item,
    )
}

/// 与 [`resolve_display_scroll_target`] 同源，但复用新展示串已解析好的顶层块区间。
pub(crate) fn resolve_display_scroll_target_with_spans(
    display_markdown: &str,
    spans: &[std::ops::Range<usize>],
    indent_map: &IndentMap,
    anchor: SourceByteAnchor,
    preferred_offset_in_item: f32,
) -> Option<DisplayScrollTarget> {
    if spans.is_empty() {
        return None;
    }
    let mut best: Option<(u8, usize, usize)> = None;
    for (ix, span) in spans.iter().enumerate() {
        let src = indent_map.to_source(span.clone());
        let collapsed_exact = src.start == src.end && src.start == anchor.offset;
        let contains = src.start <= anchor.offset && anchor.offset < src.end;
        let end_match = src.start < src.end && anchor.offset == src.end;
        let rank = if anchor.prefer_collapsed_match {
            if collapsed_exact {
                0
            } else if contains {
                1
            } else if end_match {
                2
            } else {
                3
            }
        } else if contains {
            0
        } else if end_match {
            1
        } else if collapsed_exact {
            2
        } else {
            3
        };
        let dist = if anchor.offset < src.start {
            src.start - anchor.offset
        } else if anchor.offset > src.end {
            anchor.offset - src.end
        } else {
            0
        };
        if best.is_none_or(|(best_rank, best_dist, _)| {
            rank < best_rank || (rank == best_rank && dist < best_dist)
        }) {
            best = Some((rank, dist, ix));
        }
        if rank == 0 && dist == 0 {
            break;
        }
    }
    let (_, _, item_ix) = best?;
    let mut offset_in_item = if preferred_offset_in_item.is_finite() {
        preferred_offset_in_item.max(0.0)
    } else {
        0.0
    };
    if !anchor.prefer_collapsed_match
        && is_translation_marker_block(display_markdown, spans[item_ix].clone())
    {
        offset_in_item = offset_in_item.min(MARKER_OFFSET_CLAMP);
    }
    Some(DisplayScrollTarget {
        item_ix,
        offset_in_item,
        block_count: spans.len(),
    })
}

/// 展示 Markdown 指纹：确保延迟滚动只作用于同一次重建的展示文本。
pub(crate) fn display_fingerprint(display_markdown: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    display_markdown.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::reader_pane::translation_blocks::TranslationDisplayInput;
    use fullfold_core::translate::extract_blocks;

    fn display_for(
        md: &str,
        translations: &[(&str, &str)],
        failed: &[&str],
        mode: TranslationMode,
        indent: bool,
    ) -> (String, IndentMap) {
        let blocks = extract_blocks(md);
        let tr: HashMap<String, String> = translations
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        let fail: HashMap<String, String> = failed
            .iter()
            .map(|k| ((*k).to_string(), "err".to_string()))
            .collect();
        let input = TranslationDisplayInput {
            blocks: &blocks,
            translations: &tr,
            failed: &fail,
            mode,
        };
        IndentMap::build_display_with_translations(md, indent, "", "", Some(&input))
    }

    #[test]
    fn scroll_anchor_maps_across_inserted_translation_blocks() {
        let md = "Alpha paragraph.\n\nBeta paragraph.\n\nGamma paragraph.\n\nDelta paragraph.\n";
        let (old_display, old_map) =
            display_for(md, &[("b0", "甲")], &[], TranslationMode::Bilingual, false);
        let anchor = source_anchor_from_display_scroll(
            &old_display,
            &old_map,
            ScrollAnchor { item_ix: 3, offset_in_item: 0.0 },
            Some(40.0),
        )
        .expect("旧展示 item 3 应可换算");
        assert!(!anchor.prefer_collapsed_match);
        let (new_display, new_map) = display_for(
            md,
            &[("b0", "甲"), ("b1", "乙"), ("b2", "丙")],
            &[],
            TranslationMode::Bilingual,
            false,
        );
        let target = resolve_display_scroll_target(&new_display, &new_map, anchor, 0.0)
            .expect("新展示应可映射");
        assert_eq!(target.item_ix, 4, "插入 b1 译文行后 Gamma 段下标后移");
        assert_eq!(target.block_count, 7);
    }

    #[test]
    fn failed_marker_retry_and_original_switch_keep_anchor() {
        let md = "Alpha paragraph.\n\nBeta paragraph.\n\nGamma paragraph.\n";
        let (old_display, old_map) =
            display_for(md, &[("b0", "甲")], &["b1"], TranslationMode::Bilingual, false);
        let anchor = source_anchor_from_display_scroll(
            &old_display,
            &old_map,
            ScrollAnchor { item_ix: 3, offset_in_item: 4.0 },
            Some(24.0),
        )
        .expect("失败 marker 应可换算");
        assert!(anchor.prefer_collapsed_match);
        let (ok_display, ok_map) =
            display_for(md, &[("b0", "甲"), ("b1", "乙")], &[], TranslationMode::Bilingual, false);
        let target = resolve_display_scroll_target(&ok_display, &ok_map, anchor, 4.0)
            .expect("重试成功应回到同一行");
        assert_eq!(target.item_ix, 3);
        assert_eq!(target.offset_in_item, 4.0);
        let (orig_display, orig_map) =
            display_for(md, &[], &[], TranslationMode::Original, false);
        let target = resolve_display_scroll_target(&orig_display, &orig_map, anchor, 4.0)
            .expect("切回原文应落到对应原文段");
        assert_eq!(target.item_ix, 1, "Beta 段在原文中为 item 1");
    }

    #[test]
    fn translation_only_rewrite_and_indent_keep_anchor() {
        let md = "Alpha paragraph.\n\nBeta paragraph.\n\nGamma paragraph.\n";
        let (bi_display, bi_map) =
            display_for(md, &[("b0", "甲")], &[], TranslationMode::Bilingual, true);
        let anchor = source_anchor_from_display_scroll(
            &bi_display,
            &bi_map,
            ScrollAnchor { item_ix: 2, offset_in_item: 8.0 },
            Some(40.0),
        )
        .expect("缩进展示应可换算");
        let (only_display, only_map) =
            display_for(md, &[("b0", "甲")], &[], TranslationMode::TranslationOnly, true);
        let target = resolve_display_scroll_target(&only_display, &only_map, anchor, 8.0)
            .expect("仅译文应可映射");
        assert_eq!(target.item_ix, 1, "Beta 译文替换原文段后仍停在同一块");
        assert!(target.offset_in_item <= MARKER_OFFSET_CLAMP);
    }

    #[test]
    fn empty_and_out_of_range_anchors_fall_back_without_panic() {
        let map = IndentMap::default();
        let missing = ScrollAnchor { item_ix: 0, offset_in_item: 0.0 };
        assert_eq!(
            source_anchor_from_display_scroll("", &map, missing, None),
            None
        );
        assert_eq!(
            source_anchor_from_display_scroll("   \n", &map, ScrollAnchor { item_ix: 0, offset_in_item: f32::NAN }, None),
            None
        );
        let anchor = SourceByteAnchor { offset: 0, prefer_collapsed_match: false };
        assert_eq!(resolve_display_scroll_target("", &map, anchor, 0.0), None);
        let md = "Only paragraph.\n";
        assert_eq!(
            source_anchor_from_display_scroll(md, &map, ScrollAnchor { item_ix: 9, offset_in_item: 0.0 }, Some(10.0)),
            None
        );
        let out_of_range = SourceByteAnchor { offset: 9999, prefer_collapsed_match: false };
        let target = resolve_display_scroll_target(md, &map, out_of_range, f32::NAN)
            .expect("越界锚退到最近块而不 panic");
        assert_eq!(target.item_ix, 0);
        assert_eq!(target.offset_in_item, 0.0);
        assert_ne!(display_fingerprint(md), display_fingerprint("Changed.\n"));
    }
    #[test]
    fn failure_reason_maps_transport_errors_to_human_kinds() {
        assert_eq!(
            translation_failure_kind("网络错误：Google 通道失败（接口返回 500：<html>Error 500</html>）"),
            TranslationFailureKind::Busy
        );
        assert_eq!(
            translation_failure_kind("网络错误：request timeout"),
            TranslationFailureKind::Busy
        );
        assert_eq!(
            translation_failure_kind("鉴权失败：HTTP 401 Invalid key"),
            TranslationFailureKind::Auth
        );
        assert_eq!(
            translation_failure_kind("配置缺失：尚未配置 DeepL API Key"),
            TranslationFailureKind::Config
        );
        assert_eq!(
            translation_failure_kind("响应解析失败：Google 响应缺少片段数组"),
            TranslationFailureKind::Unavailable
        );
    }

}
