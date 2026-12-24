//! 冲突卡词级差异 → 左右栏分段渲染映射（纯数据，供 GPUI 渲染与单测共用）。

use fullfold_core::sync::merge::{word_diff, WordDiffKind};
use fullfold_core::sync::ConflictRecordDraft;

use super::format::format_cloud_day_time;

/// 单侧段落：纯文本 + 高亮字节区间。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffPassage {
    /// 本侧全文（左列 = 本机，右列 = 对端）。
    pub text: String,
    /// 需要高亮的字节区间（左列标 `OursOnly`，右列标 `TheirsOnly`）。
    pub marks: Vec<(usize, usize)>,
}

/// 一处差异的左右对照。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictChangeView {
    /// `第 i 处`；全文回退差异时为 `None`。
    pub title: Option<String>,
    /// 本机侧。
    pub ours: DiffPassage,
    /// 对端侧。
    pub theirs: DiffPassage,
}

fn build_passage(segments: &[(WordDiffKind, &str)], keep_ours: bool) -> DiffPassage {
    let mut text = String::new();
    let mut marks = Vec::new();
    for (kind, segment) in segments {
        let include = match (kind, keep_ours) {
            (WordDiffKind::Same, _) => true,
            (WordDiffKind::OursOnly, true) => true,
            (WordDiffKind::TheirsOnly, false) => true,
            _ => false,
        };
        if !include {
            continue;
        }
        let start = text.len();
        text.push_str(segment);
        let mark = matches!(
            (kind, keep_ours),
            (WordDiffKind::OursOnly, true) | (WordDiffKind::TheirsOnly, false)
        );
        if mark {
            marks.push((start, text.len()));
        }
    }
    DiffPassage { text, marks }
}

fn change_from_texts(
    title: Option<String>,
    ours_text: &str,
    theirs_text: &str,
) -> Option<ConflictChangeView> {
    if ours_text == theirs_text {
        return None;
    }
    let segments = word_diff(ours_text, theirs_text);
    if segments.is_empty() {
        return None;
    }
    let borrowed: Vec<(WordDiffKind, &str)> = segments
        .iter()
        .map(|segment| (segment.kind, segment.text.as_str()))
        .collect();
    Some(ConflictChangeView {
        title,
        ours: build_passage(&borrowed, true),
        theirs: build_passage(&borrowed, false),
    })
}

/// 按冲突记录构造逐处对照；`blocks` 为空时退回全文词级差异，完全相同则不产生条目。
pub fn conflict_changes(record: &ConflictRecordDraft) -> Vec<ConflictChangeView> {
    if !record.blocks.is_empty() {
        return record
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| {
                change_from_texts(
                    Some(format!("第 {} 处", index + 1)),
                    &block.ours,
                    &block.theirs,
                )
            })
            .collect();
    }
    change_from_texts(None, &record.ours_text, &record.theirs_text)
        .into_iter()
        .collect()
}

/// 冲突卡标题：`有 N 处来自另一台设备的离线修改`（N 取重叠块数，全文回退时按 1 处）。
pub fn conflict_change_count(record: &ConflictRecordDraft) -> usize {
    if !record.blocks.is_empty() {
        record.blocks.len()
    } else {
        usize::from(record.ours_text != record.theirs_text)
    }
}

/// 冲突卡标题：`有 N 处来自另一台设备的离线修改`（N 取重叠块数，全文回退时按 1 处）。
pub fn conflict_heading(record: &ConflictRecordDraft) -> String {
    format!(
        "有 {} 处来自另一台设备的离线修改",
        conflict_change_count(record)
    )
}

/// 冲突卡副标题：`{时间} · 当前先展示本机内容，旧版本会自动保留 30 天`。
pub fn conflict_subtitle(record: &ConflictRecordDraft, now_ms: i64) -> String {
    let time = format_cloud_day_time(record.theirs_updated_at_ms, now_ms);
    if time.is_empty() {
        "当前先展示本机内容，旧版本会自动保留 30 天".to_string()
    } else {
        format!("{time} · 当前先展示本机内容，旧版本会自动保留 30 天")
    }
}

/// 版本历史列表时间文案：`今天/昨天 HH:MM` 或 `MM-DD HH:MM`。
pub fn version_time_label(entry: &fullfold_core::sync::VersionEntry, now_ms: i64) -> String {
    format_cloud_day_time(entry.time_ms, now_ms)
}

/// 按条目 ID 找到第一条待处理冲突（阅读器内嵌卡只展示当前文章的冲突）。
pub fn conflict_for_item<'a>(
    conflicts: &'a [ConflictRecordDraft],
    item_id: &str,
) -> Option<&'a ConflictRecordDraft> {
    conflicts.iter().find(|conflict| conflict.item_id == item_id)
}

/// 当前文章待处理冲突数量（用于卡片副标题「另有 N 处待处理」）。
pub fn open_conflict_count_for_item(conflicts: &[ConflictRecordDraft], item_id: &str) -> usize {
    conflicts
        .iter()
        .filter(|conflict| conflict.item_id == item_id)
        .count()
}
