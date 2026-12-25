//! 云同步三方合并：资产、条目、正文块、库元数据与删除墓碑。
//!
//! 合并以 `ours`（本机）为基准输出 `Merged.snapshot`（可直接上传/落盘），并在
//! `MergeReport` 中报告相对 `ours` 的新增/更新/删除、保留双份、正文合并与冲突草稿。
//! 自动合并优先：只有「离线分叉 > 5 分钟且双端各改 ≥ 3 个正文块」才生成冲突草稿。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::sync::protocol::{sha256_hex, TreeEntry, OBJECT_VERSION};
use crate::sync::snapshot::{
    canonicalize_shared_library, canonicalize_tombstones, sanitize_item_json, ItemTombstone,
    SharedItem, SharedLibrary, Snapshot, CANONICAL_LIBRARY_FIELDS, LOCAL_LIBRARY_FIELDS,
};
use crate::sync::state::{
    SyncError, CONFLICT_MIN_CHANGED_BLOCKS, CONFLICT_OFFLINE_GAP_MS, TOMBSTONE_RETENTION_DAYS,
};
use crate::util::{ms_to_rfc3339, new_id, rfc3339_to_ms};

/// 合并时未显式指定设备名使用的本机默认设备 ID。
pub const DEFAULT_OURS_DEVICE: &str = "ours-device";
/// 合并时未显式指定设备名使用的对端默认设备 ID。
pub const DEFAULT_THEIRS_DEVICE: &str = "theirs-device";

/// 合并上下文。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeContext {
    /// 本次合并的当前时间（Unix 毫秒），用于墓碑登记/过期与冲突创建时间。
    pub now_ms: i64,
    /// 本机设备 ID。
    pub ours_device: String,
    /// 对端设备 ID。
    pub theirs_device: String,
    /// 当前活跃设备 ID 列表（墓碑清理需全部见过才移除）。
    pub active_devices: Vec<String>,
}

impl Default for MergeContext {
    fn default() -> Self {
        Self {
            now_ms: 0,
            ours_device: DEFAULT_OURS_DEVICE.to_string(),
            theirs_device: DEFAULT_THEIRS_DEVICE.to_string(),
            active_devices: Vec::new(),
        }
    }
}

impl MergeContext {
    /// 构造显式上下文的快捷方式。
    pub fn new(
        now_ms: i64,
        ours_device: impl Into<String>,
        theirs_device: impl Into<String>,
        active_devices: Vec<String>,
    ) -> Self {
        Self {
            now_ms,
            ours_device: ours_device.into(),
            theirs_device: theirs_device.into(),
            active_devices,
        }
    }
}

/// 重叠冲突块的三方文本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockConflict {
    /// 基线文本。
    pub base: String,
    /// 本机文本。
    pub ours: String,
    /// 对端文本。
    pub theirs: String,
}

/// 冲突记录草稿（由 M1c 落盘到 `conflicts/<id>.json` 并展示冲突卡）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictRecordDraft {
    /// 冲突 ID：`cf_<26 位 ULID>`。
    pub id: String,
    /// 条目 ID。
    pub item_id: String,
    /// 冲突正文的完整相对路径（`<条目目录>/files/content.md`）。
    pub path: String,
    /// 创建时间（Unix 毫秒）。
    pub created_ms: i64,
    /// 基线全文。
    pub base_text: String,
    /// 本机全文。
    pub ours_text: String,
    /// 对端全文。
    pub theirs_text: String,
    /// 重叠冲突块列表。
    pub blocks: Vec<BlockConflict>,
    /// 本机条目 `updated_at` 毫秒。
    pub ours_updated_at_ms: i64,
    /// 对端条目 `updated_at` 毫秒。
    pub theirs_updated_at_ms: i64,
}

/// 正文合并策略结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyMergeStrategy {
    /// 块级非重叠改动，干净合并。
    Clean,
    /// 重叠但非真冲突：后写胜，本机更新。
    OursLaterWins,
    /// 重叠但非真冲突：后写胜，对端更新。
    TheirsLaterWins,
    /// 离线分叉真冲突：主版本保留本机，并生成冲突草稿。
    ConflictRecorded,
}

/// 一次正文合并的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyMergeOutcome {
    /// 条目 ID。
    pub item_id: String,
    /// 正文完整相对路径。
    pub path: String,
    /// 合并后的正文（冲突时为保留的本机版本）。
    pub merged_text: String,
    /// 采用的策略。
    pub strategy: BodyMergeStrategy,
    /// 重叠冲突块。
    pub block_conflicts: Vec<BlockConflict>,
    /// 本机相对基线改动的块数。
    pub ours_changed_blocks: usize,
    /// 对端相对基线改动的块数。
    pub theirs_changed_blocks: usize,
    /// 本机条目更新时间（Unix 毫秒）。
    pub ours_updated_at_ms: i64,
    /// 对端条目更新时间（Unix 毫秒）。
    pub theirs_updated_at_ms: i64,
}

/// 词级差异片段类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordDiffKind {
    /// 两侧相同。
    Same,
    /// 仅本机有。
    OursOnly,
    /// 仅对端有。
    TheirsOnly,
}

/// 词级差异片段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordDiffSegment {
    /// 片段类型。
    pub kind: WordDiffKind,
    /// 片段文本。
    pub text: String,
}

/// 同路径双边改不同内容时保留双份的记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptBoth {
    /// 所属条目 ID（能归属到条目目录时）。
    pub item_id: Option<String>,
    /// 原路径（本机版本保留在此）。
    pub original_path: String,
    /// 对端版本写入的新路径（`<stem> (2)<ext>`）。
    pub duplicate_path: String,
    /// 本机版本 SHA-256。
    pub ours_sha: String,
    /// 对端版本 SHA-256。
    pub theirs_sha: String,
}

/// 合并报告（新增/更新/删除均相对 `ours` 计算）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeReport {
    /// 相对 `ours` 新增的资产路径。
    pub added_assets: Vec<String>,
    /// 相对 `ours` 内容更新的资产路径。
    pub updated_assets: Vec<String>,
    /// 相对 `ours` 删除的资产路径。
    pub deleted_assets: Vec<String>,
    /// 相对 `ours` 新增的条目 ID。
    pub added_items: Vec<String>,
    /// 相对 `ours` 更新的条目 ID。
    pub updated_items: Vec<String>,
    /// 相对 `ours` 删除的条目 ID。
    pub deleted_items: Vec<String>,
    /// 保留双份的资产列表。
    pub kept_both: Vec<KeptBoth>,
    /// 正文合并结果列表。
    pub body_merges: Vec<BodyMergeOutcome>,
    /// 需要记录的冲突草稿列表。
    pub conflicts: Vec<ConflictRecordDraft>,
    /// 共享库元数据是否相对 `ours` 发生变化。
    pub library_changed: bool,
    /// 墓碑集合是否相对 `ours` 发生变化。
    pub tombstones_changed: bool,
    /// 「一侧删、另一侧改 → 改方胜」的资产路径与条目 ID。
    pub delete_vs_modify: Vec<String>,
}

/// 合并结果：快照可直接上传/落盘，`report` 说明相对本机的变化。
#[derive(Debug, Clone, PartialEq)]
pub struct Merged {
    /// 合并后的完整快照。
    pub snapshot: Snapshot,
    /// 合并报告。
    pub report: MergeReport,
}

// ---------------------------------------------------------------- 正文块与词级差异

/// 按空行切分正文块并保留精确分隔；`blocks.concat() == text` 恒成立。
pub fn split_blocks(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    // 收集每一行：(起始字节, 结束字节含换行, 是否空白行)。
    let mut lines: Vec<(usize, usize, bool)> = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' || bytes[i] == b'\n' {
            let mut end = i + 1;
            if bytes[i] == b'\r' && end < bytes.len() && bytes[end] == b'\n' {
                end += 1;
            }
            let content = &text[start..i];
            lines.push((start, end, content.trim().is_empty()));
            i = end;
            start = end;
        } else {
            i += 1;
        }
    }
    if start < bytes.len() {
        let content = &text[start..];
        lines.push((start, bytes.len(), content.trim().is_empty()));
    }

    let mut blocks: Vec<String> = Vec::new();
    let mut block_start: Option<usize> = None;
    let mut index = 0usize;
    while index < lines.len() {
        let (line_start, _, blank) = lines[index];
        if block_start.is_none() {
            block_start = Some(line_start);
        }
        if !blank {
            let mut next = index + 1;
            if next < lines.len() && lines[next].2 {
                while next < lines.len() && lines[next].2 {
                    next += 1;
                }
                let end = lines[next - 1].1;
                let begin = block_start.take().unwrap_or(line_start);
                blocks.push(text[begin..end].to_string());
                index = next;
                continue;
            }
        }
        index += 1;
    }
    if let Some(begin) = block_start {
        blocks.push(text[begin..].to_string());
    }
    blocks
}

fn is_cjk(c: char) -> bool {
    matches!(
        c,
        '\u{3040}'..='\u{30FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{2FA1F}'
    )
}

fn tokenize_words(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            let start = i;
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            out.push(chars[start..i].iter().collect());
        } else if is_cjk(c) {
            out.push(c.to_string());
            i += 1;
        } else if c.is_ascii_alphanumeric() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push(chars[start..i].iter().collect());
        } else {
            out.push(c.to_string());
            i += 1;
        }
    }
    out
}

fn push_segment(out: &mut Vec<WordDiffSegment>, kind: WordDiffKind, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.kind == kind {
            last.text.push_str(text);
            return;
        }
    }
    out.push(WordDiffSegment {
        kind,
        text: text.to_string(),
    });
}

/// 词级差异：CJK 逐字、ASCII 逐词、空白成段，基于 LCS 输出红绿高亮片段。
///
/// 恒满足：所有 `Same` + `OursOnly` 片段按序拼接等于 `ours`；所有 `Same` +
/// `TheirsOnly` 片段按序拼接等于 `theirs`。
pub fn word_diff(ours: &str, theirs: &str) -> Vec<WordDiffSegment> {
    let a = tokenize_words(ours);
    let b = tokenize_words(theirs);
    let mut out: Vec<WordDiffSegment> = Vec::new();
    if a == b {
        for token in &a {
            push_segment(&mut out, WordDiffKind::Same, token);
        }
        return out;
    }
    // 先裁剪公共前后缀，缩小 DP 规模。
    let mut prefix = 0usize;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < a.len() - prefix
        && suffix < b.len() - prefix
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }
    for token in &a[..prefix] {
        push_segment(&mut out, WordDiffKind::Same, token);
    }
    let mid_a = &a[prefix..a.len() - suffix];
    let mid_b = &b[prefix..b.len() - suffix];
    let m = mid_a.len();
    let n = mid_b.len();
    if m == 0 || n == 0 {
        for token in mid_a {
            push_segment(&mut out, WordDiffKind::OursOnly, token);
        }
        for token in mid_b {
            push_segment(&mut out, WordDiffKind::TheirsOnly, token);
        }
    } else if m.saturating_mul(n) <= 4_000_000 {
        let mut dp = vec![vec![0u32; n + 1]; m + 1];
        for i in (0..m).rev() {
            for j in (0..n).rev() {
                dp[i][j] = if mid_a[i] == mid_b[j] {
                    dp[i + 1][j + 1] + 1
                } else {
                    dp[i + 1][j].max(dp[i][j + 1])
                };
            }
        }
        let mut i = 0usize;
        let mut j = 0usize;
        while i < m && j < n {
            if mid_a[i] == mid_b[j] {
                push_segment(&mut out, WordDiffKind::Same, &mid_a[i]);
                i += 1;
                j += 1;
            } else if dp[i + 1][j] >= dp[i][j + 1] {
                push_segment(&mut out, WordDiffKind::OursOnly, &mid_a[i]);
                i += 1;
            } else {
                push_segment(&mut out, WordDiffKind::TheirsOnly, &mid_b[j]);
                j += 1;
            }
        }
        while i < m {
            push_segment(&mut out, WordDiffKind::OursOnly, &mid_a[i]);
            i += 1;
        }
        while j < n {
            push_segment(&mut out, WordDiffKind::TheirsOnly, &mid_b[j]);
            j += 1;
        }
    } else {
        // 超长文本退化为整段替换，保证有界耗时且拼接不变量仍成立。
        for token in mid_a {
            push_segment(&mut out, WordDiffKind::OursOnly, token);
        }
        for token in mid_b {
            push_segment(&mut out, WordDiffKind::TheirsOnly, token);
        }
    }
    for token in &a[a.len() - suffix..] {
        push_segment(&mut out, WordDiffKind::Same, token);
    }
    out
}

// ---------------------------------------------------------------- 块级三方合并

#[derive(Debug, Clone, PartialEq, Eq)]
struct Hunk {
    base_start: usize,
    base_end: usize,
    lines: Vec<String>,
}

fn diff_blocks(base: &[String], variant: &[String]) -> Vec<Hunk> {
    let m = base.len();
    let n = variant.len();
    let mut dp = vec![vec![0u32; n + 1]; m + 1];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i][j] = if base[i] == variant[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut hunks: Vec<Hunk> = Vec::new();
    let mut pending_start: Option<usize> = None;
    let mut pending_lines: Vec<String> = Vec::new();
    let mut i = 0usize;
    let mut j = 0usize;
    while i < m || j < n {
        if i < m && j < n && base[i] == variant[j] {
            if let Some(start) = pending_start.take() {
                hunks.push(Hunk {
                    base_start: start,
                    base_end: i,
                    lines: std::mem::take(&mut pending_lines),
                });
            }
            i += 1;
            j += 1;
        } else if i < m && (j == n || dp[i + 1][j] >= dp[i][j + 1]) {
            if pending_start.is_none() {
                pending_start = Some(i);
            }
            i += 1;
        } else {
            if pending_start.is_none() {
                pending_start = Some(i);
            }
            pending_lines.push(variant[j].clone());
            j += 1;
        }
    }
    if let Some(start) = pending_start.take() {
        hunks.push(Hunk {
            base_start: start,
            base_end: m,
            lines: pending_lines,
        });
    }
    hunks
}

fn changed_block_count(hunks: &[Hunk]) -> usize {
    hunks
        .iter()
        .map(|hunk| {
            let deleted = hunk.base_end.saturating_sub(hunk.base_start);
            deleted.max(hunk.lines.len())
        })
        .sum()
}

fn hunks_overlap(a: &Hunk, b: &Hunk) -> bool {
    let a_empty = a.base_start == a.base_end;
    let b_empty = b.base_start == b.base_end;
    if a_empty && b_empty {
        return a.base_start == b.base_start;
    }
    if a_empty {
        return b.base_start < a.base_start && a.base_start < b.base_end;
    }
    if b_empty {
        return a.base_start < b.base_start && b.base_start < a.base_end;
    }
    a.base_start < b.base_end && b.base_start < a.base_end
}

fn same_hunk(a: &Hunk, b: &Hunk) -> bool {
    a.base_start == b.base_start && a.base_end == b.base_end && a.lines == b.lines
}

fn apply_hunks(base: &[String], hunks: &[Hunk]) -> String {
    let mut sorted = hunks.to_vec();
    sorted.sort_by(|a, b| {
        a.base_start
            .cmp(&b.base_start)
            .then_with(|| a.base_end.cmp(&b.base_end))
    });
    let mut out = String::new();
    let mut cursor = 0usize;
    for hunk in sorted {
        if hunk.base_start > cursor {
            for block in &base[cursor..hunk.base_start] {
                out.push_str(block);
            }
        }
        for line in &hunk.lines {
            out.push_str(line);
        }
        cursor = cursor.max(hunk.base_end);
    }
    if cursor < base.len() {
        for block in &base[cursor..] {
            out.push_str(block);
        }
    }
    out
}

fn apply_hunks_in_region(base: &[String], start: usize, end: usize, hunks: &[Hunk]) -> String {
    let mut sorted: Vec<&Hunk> = hunks
        .iter()
        .filter(|hunk| hunk.base_start >= start && hunk.base_end <= end)
        .collect();
    sorted.sort_by(|a, b| {
        a.base_start
            .cmp(&b.base_start)
            .then_with(|| a.base_end.cmp(&b.base_end))
    });
    let mut out = String::new();
    let mut cursor = start;
    for hunk in sorted {
        if hunk.base_start < cursor {
            continue;
        }
        for block in &base[cursor..hunk.base_start] {
            out.push_str(block);
        }
        for line in &hunk.lines {
            out.push_str(line);
        }
        cursor = cursor.max(hunk.base_end);
    }
    if cursor < end {
        for block in &base[cursor..end] {
            out.push_str(block);
        }
    }
    out
}

fn ours_is_newer(
    ours_ms: i64,
    ours_rev: u64,
    theirs_ms: i64,
    theirs_rev: u64,
    ctx: &MergeContext,
) -> bool {
    if ours_ms != theirs_ms {
        return ours_ms > theirs_ms;
    }
    if ours_rev != theirs_rev {
        return ours_rev > theirs_rev;
    }
    ctx.ours_device >= ctx.theirs_device
}

struct BodyMergeResult {
    merged_text: String,
    strategy: BodyMergeStrategy,
    block_conflicts: Vec<BlockConflict>,
    ours_changed_blocks: usize,
    theirs_changed_blocks: usize,
}

fn merge_body_text(
    base_text: &str,
    ours_text: &str,
    theirs_text: &str,
    ours_ms: i64,
    ours_rev: u64,
    theirs_ms: i64,
    theirs_rev: u64,
    ctx: &MergeContext,
) -> BodyMergeResult {
    let base = split_blocks(base_text);
    let ours = split_blocks(ours_text);
    let theirs = split_blocks(theirs_text);
    let ours_hunks = diff_blocks(&base, &ours);
    let theirs_hunks = diff_blocks(&base, &theirs);
    let ours_changed_blocks = changed_block_count(&ours_hunks);
    let theirs_changed_blocks = changed_block_count(&theirs_hunks);

    // 找重叠且内容不同的冲突区间。
    let mut intervals: Vec<(usize, usize)> = Vec::new();
    for oh in &ours_hunks {
        for th in &theirs_hunks {
            if same_hunk(oh, th) {
                continue;
            }
            if hunks_overlap(oh, th) {
                intervals.push((
                    oh.base_start.min(th.base_start),
                    oh.base_end.max(th.base_end),
                ));
            }
        }
    }
    intervals.sort();
    let mut merged_intervals: Vec<(usize, usize)> = Vec::new();
    for (start, end) in intervals {
        if let Some(last) = merged_intervals.last_mut() {
            let connected = start <= last.1 || (start == last.0 && end == last.1);
            if connected {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged_intervals.push((start, end));
    }

    if merged_intervals.is_empty() {
        let mut all: Vec<Hunk> = Vec::new();
        for hunk in ours_hunks.into_iter().chain(theirs_hunks.into_iter()) {
            if !all.iter().any(|existing| same_hunk(existing, &hunk)) {
                all.push(hunk);
            }
        }
        return BodyMergeResult {
            merged_text: apply_hunks(&base, &all),
            strategy: BodyMergeStrategy::Clean,
            block_conflicts: Vec::new(),
            ours_changed_blocks,
            theirs_changed_blocks,
        };
    }

    let block_conflicts: Vec<BlockConflict> = merged_intervals
        .iter()
        .map(|(start, end)| BlockConflict {
            base: base[*start..*end].concat(),
            ours: apply_hunks_in_region(&base, *start, *end, &ours_hunks),
            theirs: apply_hunks_in_region(&base, *start, *end, &theirs_hunks),
        })
        .collect();

    let offline_gap = ours_ms.abs_diff(theirs_ms) > CONFLICT_OFFLINE_GAP_MS as u64;
    let true_conflict = ours_changed_blocks >= CONFLICT_MIN_CHANGED_BLOCKS
        && theirs_changed_blocks >= CONFLICT_MIN_CHANGED_BLOCKS
        && offline_gap;
    if true_conflict {
        return BodyMergeResult {
            merged_text: ours_text.to_string(),
            strategy: BodyMergeStrategy::ConflictRecorded,
            block_conflicts,
            ours_changed_blocks,
            theirs_changed_blocks,
        };
    }
    let ours_wins = ours_is_newer(ours_ms, ours_rev, theirs_ms, theirs_rev, ctx);
    let (merged_text, strategy) = if ours_wins {
        (ours_text.to_string(), BodyMergeStrategy::OursLaterWins)
    } else {
        (theirs_text.to_string(), BodyMergeStrategy::TheirsLaterWins)
    };
    BodyMergeResult {
        merged_text,
        strategy,
        block_conflicts,
        ours_changed_blocks,
        theirs_changed_blocks,
    }
}

// ---------------------------------------------------------------- 通用值合并工具

fn opt_json_eq(a: Option<&serde_json::Value>, b: Option<&serde_json::Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => x == y,
        (None, Some(serde_json::Value::Null)) | (Some(serde_json::Value::Null), None) => true,
        _ => false,
    }
}

fn is_deleted_value(value: Option<&serde_json::Value>) -> bool {
    match value {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::String(text)) => !text.trim().is_empty(),
        Some(serde_json::Value::Number(number)) => number.as_i64() != Some(0),
        Some(serde_json::Value::Bool(flag)) => *flag,
        Some(serde_json::Value::Object(object)) => {
            is_deleted_value(object.get("deleted_at"))
        }
        Some(serde_json::Value::Array(_)) => false,
    }
}

fn map_eq_normalized(
    a: &serde_json::Map<String, serde_json::Value>,
    b: &serde_json::Map<String, serde_json::Value>,
) -> bool {
    let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    for key in keys {
        let va = a.get(key);
        let vb = b.get(key);
        if !opt_json_eq(va, vb) {
            return false;
        }
    }
    true
}

fn map_eq_except(
    a: &serde_json::Map<String, serde_json::Value>,
    b: &serde_json::Map<String, serde_json::Value>,
    skip: &[&str],
) -> bool {
    let keys: BTreeSet<&String> = a
        .keys()
        .chain(b.keys())
        .filter(|key| !skip.contains(&key.as_str()))
        .collect();
    for key in keys {
        if !opt_json_eq(a.get(key), b.get(key)) {
            return false;
        }
    }
    true
}

fn map_without_meta(
    map: &serde_json::Map<String, serde_json::Value>,
) -> serde_json::Map<String, serde_json::Value> {
    let mut out = map.clone();
    out.remove("updated_at");
    out.remove("rev");
    out
}

fn merge_deleted_field(
    base: Option<&serde_json::Value>,
    ours: Option<&serde_json::Value>,
    theirs: Option<&serde_json::Value>,
    ours_other_changed: bool,
    theirs_other_changed: bool,
    ours_wins: bool,
) -> Option<serde_json::Value> {
    let ours_changed = !opt_json_eq(ours, base);
    let theirs_changed = !opt_json_eq(theirs, base);
    if !ours_changed && !theirs_changed {
        return base.cloned();
    }
    if ours_changed && !theirs_changed {
        if is_deleted_value(ours) && theirs_other_changed {
            return theirs.cloned();
        }
        return ours.cloned();
    }
    if theirs_changed && !ours_changed {
        if is_deleted_value(theirs) && ours_other_changed {
            return ours.cloned();
        }
        return theirs.cloned();
    }
    let ours_deleted = is_deleted_value(ours);
    let theirs_deleted = is_deleted_value(theirs);
    let chosen = match (ours_deleted, theirs_deleted) {
        (true, true) => {
            if ours_wins {
                ours
            } else {
                theirs
            }
        }
        (true, false) => theirs,
        (false, true) => ours,
        (false, false) => {
            if ours_wins {
                ours
            } else {
                theirs
            }
        }
    };
    chosen.cloned()
}

pub(crate) fn element_key(value: &serde_json::Value) -> String {
    if let Some(object) = value.as_object() {
        if let Some(id) = object.get("id").and_then(|v| v.as_str()) {
            if !id.trim().is_empty() {
                return format!("id:{id}");
            }
        }
    }
    format!(
        "json:{}",
        serde_json::to_string(value).unwrap_or_default()
    )
}

fn array_by_key(array: &[serde_json::Value]) -> BTreeMap<String, serde_json::Value> {
    let mut out = BTreeMap::new();
    for value in array {
        out.entry(element_key(value)).or_insert_with(|| value.clone());
    }
    out
}

fn ordered_keys(
    base: Option<&[serde_json::Value]>,
    ours: &[serde_json::Value],
    theirs: &[serde_json::Value],
) -> Vec<String> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out: Vec<String> = Vec::new();
    for source in [base, Some(ours), Some(theirs)] {
        if let Some(array) = source {
            for value in array {
                let key = element_key(value);
                if seen.insert(key.clone()) {
                    out.push(key);
                }
            }
        }
    }
    out
}

fn element_updated_at(value: &serde_json::Value) -> Option<i64> {
    value
        .as_object()
        .and_then(|object| object.get("updated_at"))
        .and_then(|v| v.as_i64())
}

fn merge_video_identity(merged: &mut serde_json::Value, other: &serde_json::Value) {
    let (Some(target), Some(other_obj)) = (merged.as_object_mut(), other.as_object()) else {
        return;
    };
    target.remove("file");
    for key in ["content_sha256", "content_bytes"] {
        let missing = target.get(key).map_or(true, |v| v.is_null());
        if missing {
            if let Some(value) = other_obj.get(key) {
                if !value.is_null() {
                    target.insert(key.to_string(), value.clone());
                }
            }
        }
    }
}

fn merge_entity_array(
    field: &str,
    base: Option<&[serde_json::Value]>,
    ours: &[serde_json::Value],
    theirs: &[serde_json::Value],
    ours_wins: bool,
) -> Vec<serde_json::Value> {
    let base_map = base.map(array_by_key).unwrap_or_default();
    let ours_map = array_by_key(ours);
    let theirs_map = array_by_key(theirs);
    let keys = ordered_keys(base, ours, theirs);
    let mut out: Vec<serde_json::Value> = Vec::new();
    for key in keys {
        let b = base_map.get(&key);
        let o = ours_map.get(&key);
        let t = theirs_map.get(&key);
        let chosen: Option<serde_json::Value> = if opt_json_eq(o, t) {
            o.cloned()
        } else if opt_json_eq(o, b) {
            t.cloned()
        } else if opt_json_eq(t, b) {
            o.cloned()
        } else {
            match (o, t) {
                (None, Some(tv)) => Some(tv.clone()),
                (Some(ov), None) => Some(ov.clone()),
                (None, None) => None,
                (Some(ov), Some(tv)) => {
                    let use_ours = match (element_updated_at(ov), element_updated_at(tv)) {
                        (Some(a), Some(b)) if a != b => a > b,
                        _ => ours_wins,
                    };
                    let (winner, other) = if use_ours { (ov, tv) } else { (tv, ov) };
                    let mut merged = winner.clone();
                    if field == "videos" {
                        merge_video_identity(&mut merged, other);
                    }
                    Some(merged)
                }
            }
        };
        if let Some(mut value) = chosen {
            if field == "videos" {
                if let Some(object) = value.as_object_mut() {
                    object.remove("file");
                }
            }
            out.push(value);
        }
    }
    out
}

fn merge_item_fields(
    base: Option<&SharedItem>,
    ours: &SharedItem,
    theirs: &SharedItem,
    ctx: &MergeContext,
) -> Result<SharedItem, SyncError> {
    let empty = serde_json::Map::new();
    let base_obj = base
        .and_then(|item| item.json.as_object())
        .unwrap_or(&empty);
    let ours_obj = ours
        .json
        .as_object()
        .ok_or_else(|| SyncError::Invalid(format!("条目 {} 不是 JSON 对象", ours.id)))?;
    let theirs_obj = theirs
        .json
        .as_object()
        .ok_or_else(|| SyncError::Invalid(format!("条目 {} 不是 JSON 对象", theirs.id)))?;
    let ours_wins = ours_is_newer(
        ours.updated_at_ms,
        ours.rev,
        theirs.updated_at_ms,
        theirs.rev,
        ctx,
    );
    let ours_other_changed = !map_eq_except(
        ours_obj,
        base_obj,
        &["deleted_at", "updated_at", "rev"],
    );
    let theirs_other_changed = !map_eq_except(
        theirs_obj,
        base_obj,
        &["deleted_at", "updated_at", "rev"],
    );

    let keys: BTreeSet<String> = base_obj
        .keys()
        .chain(ours_obj.keys())
        .chain(theirs_obj.keys())
        .cloned()
        .collect();
    let mut result = serde_json::Map::new();
    for key in &keys {
        if key == "updated_at" || key == "rev" {
            continue;
        }
        if key == "deleted_at" {
            if let Some(value) = merge_deleted_field(
                base_obj.get(key),
                ours_obj.get(key),
                theirs_obj.get(key),
                ours_other_changed,
                theirs_other_changed,
                ours_wins,
            ) {
                result.insert(key.clone(), value);
            }
            continue;
        }
        let is_entity_array = matches!(
            key.as_str(),
            "highlights" | "image_notes" | "video_notes" | "videos"
        );
        let values_are_array_or_absent = [ours_obj.get(key), theirs_obj.get(key), base_obj.get(key)]
            .iter()
            .all(|value| matches!(value, None | Some(serde_json::Value::Array(_))));
        if is_entity_array && values_are_array_or_absent {
            let b_arr = base_obj.get(key).and_then(|v| v.as_array());
            let o_arr = ours_obj.get(key).and_then(|v| v.as_array());
            let t_arr = theirs_obj.get(key).and_then(|v| v.as_array());
            let merged = merge_entity_array(
                key,
                b_arr.map(Vec::as_slice),
                o_arr.map(Vec::as_slice).unwrap_or(&[]),
                t_arr.map(Vec::as_slice).unwrap_or(&[]),
                ours_wins,
            );
            if !merged.is_empty() || ours_obj.get(key).is_some() || theirs_obj.get(key).is_some() {
                result.insert(key.clone(), serde_json::Value::Array(merged));
            }
            continue;
        }
        let b = base_obj.get(key);
        let o = ours_obj.get(key);
        let t = theirs_obj.get(key);
        let chosen: Option<&serde_json::Value> = if opt_json_eq(o, t) {
            o
        } else if opt_json_eq(o, b) {
            t
        } else if opt_json_eq(t, b) {
            o
        } else if ours_wins {
            o
        } else {
            t
        };
        if let Some(value) = chosen {
            result.insert(key.clone(), value.clone());
        }
    }
    if !result.contains_key("id") {
        result.insert(
            "id".to_string(),
            serde_json::Value::String(ours.id.clone()),
        );
    }

    // 重新计算 updated_at / rev。
    let merged_core = result.clone();
    let ours_core = map_without_meta(ours_obj);
    let theirs_core = map_without_meta(theirs_obj);
    let eq_ours = map_eq_normalized(&merged_core, &ours_core);
    let eq_theirs = map_eq_normalized(&merged_core, &theirs_core);
    let meta_source: Option<serde_json::Map<String, serde_json::Value>> =
        if eq_ours && !eq_theirs {
            Some(ours_obj.clone())
        } else if eq_theirs && !eq_ours {
            Some(theirs_obj.clone())
        } else if eq_ours && eq_theirs {
            Some(if ours_wins {
                ours_obj.clone()
            } else {
                theirs_obj.clone()
            })
        } else {
            None
        };
    if let Some(source) = meta_source {
        if let Some(value) = source.get("updated_at") {
            if !value.is_null() {
                result.insert("updated_at".to_string(), value.clone());
            }
        }
        if let Some(value) = source.get("rev") {
            if !value.is_null() {
                result.insert("rev".to_string(), value.clone());
            }
        }
    } else {
        let base_ms = ours.updated_at_ms.max(theirs.updated_at_ms);
        let ts_ms = if base_ms > 0 { base_ms } else { ctx.now_ms };
        result.insert(
            "updated_at".to_string(),
            serde_json::Value::String(ms_to_rfc3339(ts_ms)),
        );
        let rev = ours.rev.max(theirs.rev).saturating_add(1);
        if rev > 0 {
            result.insert("rev".to_string(), serde_json::Value::from(rev));
        }
    }

    let cleaned = sanitize_item_json(&serde_json::Value::Object(result));
    let updated_at_ms = cleaned
        .get("updated_at")
        .and_then(|v| v.as_str())
        .and_then(rfc3339_to_ms)
        .unwrap_or(0);
    let rev = cleaned
        .get("rev")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let deleted = cleaned
        .get("deleted_at")
        .and_then(|v| v.as_str())
        .is_some_and(|value| !value.trim().is_empty());
    let json_bytes = serde_json::to_vec(&cleaned)?;
    let json_sha = sha256_hex(&json_bytes);
    Ok(SharedItem {
        id: ours.id.clone(),
        path: ours.path.clone(),
        updated_at_ms,
        rev,
        deleted,
        json: cleaned,
        json_sha,
        json_bytes,
    })
}

fn same_item(a: &SharedItem, b: &SharedItem) -> bool {
    a.json_sha == b.json_sha && a.path == b.path
}

// ---------------------------------------------------------------- 库元数据合并

fn record_updated_at(value: Option<&serde_json::Value>) -> i64 {
    value
        .and_then(|v| v.as_object())
        .and_then(|object| object.get("updated_at"))
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
}

fn pick_larger_json(
    ours: Option<&serde_json::Value>,
    theirs: Option<&serde_json::Value>,
) -> Option<serde_json::Value> {
    match (ours, theirs) {
        (None, other) | (other, None) => other.cloned(),
        (Some(a), Some(b)) => {
            let sa = serde_json::to_string(a).unwrap_or_default();
            let sb = serde_json::to_string(b).unwrap_or_default();
            Some(if sa >= sb { a.clone() } else { b.clone() })
        }
    }
}

/// 逐元素三方合并（文件夹记录 / 标签样式记录 / 数组实体）：
/// 未变更取原样；单边改动取改方；删改相遇改方胜；双方都改按 `updated_at` 新者胜。
fn merge_entity_record(
    base: Option<&serde_json::Value>,
    ours: Option<&serde_json::Value>,
    theirs: Option<&serde_json::Value>,
) -> Option<serde_json::Value> {
    if opt_json_eq(ours, theirs) {
        return ours.cloned();
    }
    if opt_json_eq(ours, base) {
        return theirs.cloned();
    }
    if opt_json_eq(theirs, base) {
        return ours.cloned();
    }
    let ours_deleted = is_deleted_value(ours);
    let theirs_deleted = is_deleted_value(theirs);
    match (ours_deleted, theirs_deleted) {
        (false, true) => return ours.cloned(),
        (true, false) => return theirs.cloned(),
        (true, true) => {
            match (ours, theirs) {
                (Some(_), None) => return ours.cloned(),
                (None, Some(_)) => return theirs.cloned(),
                _ => {}
            }
            let (ou, tu) = (record_updated_at(ours), record_updated_at(theirs));
            if ou != tu {
                return if ou > tu { ours } else { theirs }.cloned();
            }
            return pick_larger_json(ours, theirs);
        }
        (false, false) => {
            let (ou, tu) = (record_updated_at(ours), record_updated_at(theirs));
            if ou != tu {
                return if ou > tu { ours } else { theirs }.cloned();
            }
            return pick_larger_json(ours, theirs);
        }
    }
}

fn merge_scalar_ours_wins(
    base: Option<&serde_json::Value>,
    ours: Option<&serde_json::Value>,
    theirs: Option<&serde_json::Value>,
) -> Option<serde_json::Value> {
    if opt_json_eq(ours, theirs) {
        return ours.cloned();
    }
    if opt_json_eq(ours, base) {
        return theirs.cloned();
    }
    if opt_json_eq(theirs, base) {
        return ours.cloned();
    }
    ours.cloned().or_else(|| theirs.cloned())
}

fn merge_tag_set(base: &[String], ours: &[String], theirs: &[String]) -> Vec<String> {
    let base_set: BTreeSet<&str> = base.iter().map(String::as_str).collect();
    let ours_set: BTreeSet<&str> = ours.iter().map(String::as_str).collect();
    let theirs_set: BTreeSet<&str> = theirs.iter().map(String::as_str).collect();
    let mut out: Vec<String> = Vec::new();
    let mut push = |tag: &str| {
        if !out.iter().any(|existing| existing == tag) {
            out.push(tag.to_string());
        }
    };
    for tag in base {
        if ours_set.contains(tag.as_str()) && theirs_set.contains(tag.as_str()) {
            push(tag);
        }
    }
    let mut new_tags: BTreeSet<String> = BTreeSet::new();
    for tag in ours.iter().chain(theirs.iter()) {
        if !base_set.contains(tag.as_str()) {
            new_tags.insert(tag.clone());
        }
    }
    for tag in new_tags {
        push(&tag);
    }
    out
}

fn string_array(value: Option<&serde_json::Value>) -> Result<Vec<String>, SyncError> {
    match value {
        None => Ok(Vec::new()),
        Some(serde_json::Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let Some(text) = item.as_str() else {
                    return Err(SyncError::Invalid("标签列表包含非字符串".to_string()));
                };
                out.push(text.to_string());
            }
            Ok(out)
        }
        Some(_) => Err(SyncError::Invalid("标签列表不是数组".to_string())),
    }
}

fn merge_library(
    base: Option<&SharedLibrary>,
    ours: &SharedLibrary,
    theirs: &SharedLibrary,
) -> Result<(SharedLibrary, bool), SyncError> {
    let empty = serde_json::Map::new();
    let base_obj = match base {
        Some(library) => library
            .json
            .get("library")
            .and_then(|v| v.as_object())
            .ok_or_else(|| SyncError::Invalid("基线库元数据缺少 library 对象".to_string()))?,
        None => &empty,
    };
    let ours_obj = ours
        .json
        .get("library")
        .and_then(|v| v.as_object())
        .ok_or_else(|| SyncError::Invalid("本机库元数据缺少 library 对象".to_string()))?;
    let theirs_obj = theirs
        .json
        .get("library")
        .and_then(|v| v.as_object())
        .ok_or_else(|| SyncError::Invalid("对端库元数据缺少 library 对象".to_string()))?;

    // folders：按 id 逐元素三方。
    let empty_array: Vec<serde_json::Value> = Vec::new();
    let folders_of = |object: &serde_json::Map<String, serde_json::Value>| {
        object
            .get("folders")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
    };
    let base_folders = folders_of(base_obj);
    let ours_folders = folders_of(ours_obj);
    let theirs_folders = folders_of(theirs_obj);
    let base_map = array_by_key(&base_folders);
    let ours_map = array_by_key(&ours_folders);
    let theirs_map = array_by_key(&theirs_folders);
    let mut merged_folders: Vec<serde_json::Value> = Vec::new();
    for key in ordered_keys(
        Some(base_folders.as_slice()),
        &ours_folders,
        &theirs_folders,
    ) {
        if let Some(record) = merge_entity_record(
            base_map.get(&key),
            ours_map.get(&key),
            theirs_map.get(&key),
        ) {
            merged_folders.push(record);
        }
    }

    // tag_styles：按键逐元素三方。
    let styles_of = |object: &serde_json::Map<String, serde_json::Value>| {
        object
            .get("tag_styles")
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default()
    };
    let base_styles = styles_of(base_obj);
    let ours_styles = styles_of(ours_obj);
    let theirs_styles = styles_of(theirs_obj);
    let style_keys: BTreeSet<&String> = base_styles
        .keys()
        .chain(ours_styles.keys())
        .chain(theirs_styles.keys())
        .collect();
    let mut merged_styles = serde_json::Map::new();
    for key in style_keys {
        if let Some(record) = merge_entity_record(
            base_styles.get(key),
            ours_styles.get(key),
            theirs_styles.get(key),
        ) {
            merged_styles.insert(key.clone(), record);
        }
    }

    // clip_tags / gallery_tags：按标签名做集合三方。
    let clip_tags = merge_tag_set(
        &string_array(base_obj.get("clip_tags"))?,
        &string_array(ours_obj.get("clip_tags"))?,
        &string_array(theirs_obj.get("clip_tags"))?,
    );
    let gallery_tags = merge_tag_set(
        &string_array(base_obj.get("gallery_tags"))?,
        &string_array(ours_obj.get("gallery_tags"))?,
        &string_array(theirs_obj.get("gallery_tags"))?,
    );

    let mut inner = serde_json::Map::new();
    let schema_version = ours_obj
        .get("schema_version")
        .cloned()
        .unwrap_or_else(|| serde_json::Value::from(1));
    inner.insert("schema_version".to_string(), schema_version);
    if let Some(id) = ours_obj
        .get("id")
        .or_else(|| theirs_obj.get("id"))
        .or_else(|| base_obj.get("id"))
    {
        inner.insert("id".to_string(), id.clone());
    }
    let name = merge_scalar_ours_wins(
        base_obj.get("name"),
        ours_obj.get("name"),
        theirs_obj.get("name"),
    )
    .or_else(|| Some(serde_json::Value::String(String::new())));
    if let Some(name) = name {
        inner.insert("name".to_string(), name);
    }
    inner.insert(
        "folders".to_string(),
        serde_json::Value::Array(merged_folders),
    );
    inner.insert(
        "clip_tags".to_string(),
        serde_json::Value::Array(
            clip_tags
                .into_iter()
                .map(serde_json::Value::String)
                .collect(),
        ),
    );
    inner.insert(
        "gallery_tags".to_string(),
        serde_json::Value::Array(
            gallery_tags
                .into_iter()
                .map(serde_json::Value::String)
                .collect(),
        ),
    );
    inner.insert(
        "tag_styles".to_string(),
        serde_json::Value::Object(merged_styles),
    );

    // 其余字段（未知 extra）：三方标量合并，本机优先；按字典序排在规范字段之后。
    let other_keys: BTreeSet<&String> = base_obj
        .keys()
        .chain(ours_obj.keys())
        .chain(theirs_obj.keys())
        .filter(|key| {
            !CANONICAL_LIBRARY_FIELDS.contains(&key.as_str())
                && !LOCAL_LIBRARY_FIELDS.contains(&key.as_str())
        })
        .collect();
    for key in other_keys {
        if let Some(value) = merge_scalar_ours_wins(
            base_obj.get(key),
            ours_obj.get(key),
            theirs_obj.get(key),
        ) {
            inner.insert(key.clone(), value);
        }
    }
    let _ = empty_array;

    // 与本地快照共用同一 canonical 顺序，确保逐字节一致、合并后能收敛到「已是最新」。
    let inner = canonicalize_shared_library(&inner);
    let doc = serde_json::json!({
        "v": OBJECT_VERSION,
        "library": serde_json::Value::Object(inner),
    });
    let bytes = serde_json::to_vec(&doc)?;
    let sha = sha256_hex(&bytes);
    let changed = bytes != ours.bytes;
    Ok((SharedLibrary { json: doc, sha, bytes }, changed))
}

// ---------------------------------------------------------------- 资产辅助

fn item_id_for_asset(
    path: &str,
    ours: &Snapshot,
    theirs: &Snapshot,
    base: Option<&Snapshot>,
) -> Option<String> {
    let mut dir = path;
    while let Some(index) = dir.rfind('/') {
        dir = &dir[..index];
        let item_path = format!("{dir}/item.json");
        for snapshot in [Some(ours), Some(theirs), base.into_iter().next()].into_iter().flatten() {
            if let Some(item) = snapshot.items.values().find(|item| item.path == item_path) {
                return Some(item.id.clone());
            }
        }
    }
    None
}

fn item_for_dir<'a>(snapshot: &'a Snapshot, dir_rel: &str) -> Option<&'a SharedItem> {
    let item_path = format!("{dir_rel}/item.json");
    snapshot.items.values().find(|item| item.path == item_path)
}

fn duplicate_path_for(original: &str, occupied: &BTreeSet<String>) -> String {
    let (dir, filename) = match original.rfind('/') {
        Some(index) => (&original[..=index], &original[index + 1..]),
        None => ("", original),
    };
    let (stem, ext) = match filename.rfind('.') {
        Some(index) if index > 0 => (&filename[..index], &filename[index..]),
        _ => (filename, ""),
    };
    for n in 2..10_000u32 {
        let candidate = if dir.is_empty() {
            format!("{stem} ({n}){ext}")
        } else {
            format!("{dir}{stem} ({n}){ext}")
        };
        if !occupied.contains(&candidate) {
            return candidate;
        }
    }
    format!("{dir}{stem} (copy){ext}")
}

fn same_asset(a: &TreeEntry, b: &TreeEntry) -> bool {
    a.sha == b.sha && a.size == b.size && a.chunked == b.chunked
}

fn asset_entry_from_text(path: &str, text: &str) -> Result<TreeEntry, SyncError> {
    let bytes = text.as_bytes();
    let size = bytes.len() as u64;
    let plan = crate::sync::protocol::chunk_plan(size)?;
    Ok(TreeEntry {
        path: path.to_string(),
        sha: sha256_hex(bytes),
        size,
        chunked: plan.chunked,
    })
}

// ---------------------------------------------------------------- 主入口

/// 三方合并快照，返回可直接上传/落盘的 `Merged.snapshot` 与变更报告。
///
/// `base = None` 表示首次同步（无共同基线）；所有冲突保守保留双份或按条目
/// 更新时间较新者胜，绝不静默覆盖内容。
pub fn merge_snapshots(
    base: Option<&Snapshot>,
    ours: &Snapshot,
    theirs: &Snapshot,
    ctx: &MergeContext,
) -> Result<Merged, SyncError> {
    let mut merged_assets: BTreeMap<String, TreeEntry> = BTreeMap::new();
    let mut kept_both: Vec<KeptBoth> = Vec::new();
    let mut body_merges: Vec<BodyMergeOutcome> = Vec::new();
    let mut conflicts: Vec<ConflictRecordDraft> = Vec::new();
    let mut delete_vs_modify: Vec<String> = Vec::new();
    let mut body_bytes: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    // 排除视频路径取并集：遵循本机 sync_scope.videos=false 的口径。
    let mut excluded_video_paths: BTreeSet<String> = ours.excluded_video_paths.clone();
    excluded_video_paths.extend(theirs.excluded_video_paths.iter().cloned());

    let mut all_paths: BTreeSet<String> = BTreeSet::new();
    if let Some(base) = base {
        all_paths.extend(base.assets.keys().cloned());
    }
    all_paths.extend(ours.assets.keys().cloned());
    all_paths.extend(theirs.assets.keys().cloned());
    let mut occupied: BTreeSet<String> = all_paths.clone();
    for snapshot in [Some(ours), Some(theirs), base].into_iter().flatten() {
        for item in snapshot.items.values() {
            occupied.insert(item.path.clone());
        }
    }
    occupied.insert(crate::sync::snapshot::LIBRARY_META_PATH.to_string());
    occupied.insert(crate::sync::snapshot::TOMBSTONES_META_PATH.to_string());

    let register_kept_both = |path: &str,
                                  ours_entry: &TreeEntry,
                                  theirs_entry: &TreeEntry,
                                  merged: &mut BTreeMap<String, TreeEntry>,
                                  occupied: &mut BTreeSet<String>,
                                  kept_both: &mut Vec<KeptBoth>| {
        let dup = duplicate_path_for(path, occupied);
        occupied.insert(dup.clone());
        merged.insert(path.to_string(), ours_entry.clone());
        merged.insert(
            dup.clone(),
            TreeEntry {
                path: dup.clone(),
                ..theirs_entry.clone()
            },
        );
        let item_id = item_id_for_asset(path, ours, theirs, base);
        kept_both.push(KeptBoth {
            item_id,
            original_path: path.to_string(),
            duplicate_path: dup,
            ours_sha: ours_entry.sha.clone(),
            theirs_sha: theirs_entry.sha.clone(),
        });
    };

    for path in &all_paths {
        // 本机不管理该视频原文件：结果快照同样排除，绝不把视频拉回本机。
        if ours.excluded_video_paths.contains(path) {
            continue;
        }
        // 对端不同步视频：按本机状态处理，不把缺失当删除。
        if theirs.excluded_video_paths.contains(path) {
            if let Some(entry) = ours.assets.get(path) {
                merged_assets.insert(path.clone(), entry.clone());
            }
            continue;
        }
        let b = base.and_then(|snapshot| snapshot.assets.get(path));
        let o = ours.assets.get(path);
        let t = theirs.assets.get(path);

        match (b, o, t) {
            (Some(_b), None, None) => {}
            (Some(b), None, Some(t)) => {
                if same_asset(t, b) {
                    // 本机删除、对端未改：删除生效。
                } else {
                    merged_assets.insert(path.clone(), t.clone());
                    delete_vs_modify.push(path.clone());
                }
            }
            (Some(b), Some(o), None) => {
                if same_asset(o, b) {
                    // 对端删除、本机未改：删除生效。
                } else {
                    merged_assets.insert(path.clone(), o.clone());
                    delete_vs_modify.push(path.clone());
                }
            }
            (Some(b), Some(o), Some(t)) => {
                if same_asset(o, b) && same_asset(t, b) {
                    merged_assets.insert(path.clone(), o.clone());
                } else if same_asset(o, b) {
                    merged_assets.insert(path.clone(), t.clone());
                } else if same_asset(t, b) {
                    merged_assets.insert(path.clone(), o.clone());
                } else if same_asset(o, t) {
                    merged_assets.insert(path.clone(), o.clone());
                } else if path.ends_with("/files/content.md")
                    && base.is_some()
                    && base.and_then(|s| s.content_files.get(path)).is_some()
                    && ours.content_files.get(path).is_some()
                    && theirs.content_files.get(path).is_some()
                {
                    let base_bytes = &base.unwrap().content_files[path];
                    let ours_bytes = &ours.content_files[path];
                    let theirs_bytes = &theirs.content_files[path];
                    let dir_rel = path.strip_suffix("/files/content.md").unwrap_or("");
                    let ours_item = item_for_dir(ours, dir_rel);
                    let theirs_item = item_for_dir(theirs, dir_rel);
                    let ours_ms = ours_item.map(|i| i.updated_at_ms).unwrap_or(0);
                    let ours_rev = ours_item.map(|i| i.rev).unwrap_or(0);
                    let theirs_ms = theirs_item.map(|i| i.updated_at_ms).unwrap_or(0);
                    let theirs_rev = theirs_item.map(|i| i.rev).unwrap_or(0);
                    let base_text = String::from_utf8_lossy(base_bytes).to_string();
                    let ours_text = String::from_utf8_lossy(ours_bytes).to_string();
                    let theirs_text = String::from_utf8_lossy(theirs_bytes).to_string();
                    let outcome = merge_body_text(
                        &base_text,
                        &ours_text,
                        &theirs_text,
                        ours_ms,
                        ours_rev,
                        theirs_ms,
                        theirs_rev,
                        ctx,
                    );
                    let entry = asset_entry_from_text(path, &outcome.merged_text)?;
                    merged_assets.insert(path.clone(), entry);
                    body_bytes.insert(path.clone(), outcome.merged_text.as_bytes().to_vec());
                    let item_id = ours_item
                        .or(theirs_item)
                        .map(|item| item.id.clone())
                        .unwrap_or_default();
                    if outcome.strategy == BodyMergeStrategy::ConflictRecorded {
                        conflicts.push(ConflictRecordDraft {
                            id: new_id("cf"),
                            item_id: item_id.clone(),
                            path: path.clone(),
                            created_ms: ctx.now_ms,
                            base_text: base_text.clone(),
                            ours_text: ours_text.clone(),
                            theirs_text: theirs_text.clone(),
                            blocks: outcome.block_conflicts.clone(),
                            ours_updated_at_ms: ours_ms,
                            theirs_updated_at_ms: theirs_ms,
                        });
                    }
                    body_merges.push(BodyMergeOutcome {
                        item_id,
                        path: path.clone(),
                        merged_text: outcome.merged_text,
                        strategy: outcome.strategy,
                        block_conflicts: outcome.block_conflicts,
                        ours_changed_blocks: outcome.ours_changed_blocks,
                        theirs_changed_blocks: outcome.theirs_changed_blocks,
                        ours_updated_at_ms: ours_ms,
                        theirs_updated_at_ms: theirs_ms,
                    });
                } else {
                    register_kept_both(
                        path,
                        o,
                        t,
                        &mut merged_assets,
                        &mut occupied,
                        &mut kept_both,
                    );
                }
            }
            (None, None, None) => {}
            (None, Some(o), None) => {
                merged_assets.insert(path.clone(), o.clone());
            }
            (None, None, Some(t)) => {
                merged_assets.insert(path.clone(), t.clone());
            }
            (None, Some(o), Some(t)) => {
                if same_asset(o, t) {
                    merged_assets.insert(path.clone(), o.clone());
                } else {
                    register_kept_both(
                        path,
                        o,
                        t,
                        &mut merged_assets,
                        &mut occupied,
                        &mut kept_both,
                    );
                }
            }
        }
    }

    // ---------------- 条目合并 ----------------
    let mut all_ids: BTreeSet<String> = BTreeSet::new();
    if let Some(base) = base {
        all_ids.extend(base.items.keys().cloned());
    }
    all_ids.extend(ours.items.keys().cloned());
    all_ids.extend(theirs.items.keys().cloned());
    let mut merged_items: BTreeMap<String, SharedItem> = BTreeMap::new();
    for id in &all_ids {
        let b = base.and_then(|snapshot| snapshot.items.get(id));
        let o = ours.items.get(id);
        let t = theirs.items.get(id);
        let merged: Option<SharedItem> = match (b, o, t) {
            (Some(_), None, None) => None,
            (Some(b), None, Some(t)) => {
                if same_item(b, t) {
                    None
                } else {
                    delete_vs_modify.push(id.clone());
                    Some(t.clone())
                }
            }
            (Some(b), Some(o), None) => {
                if same_item(o, b) {
                    None
                } else {
                    delete_vs_modify.push(id.clone());
                    Some(o.clone())
                }
            }
            (Some(b), Some(o), Some(t)) => {
                if same_item(o, b) && same_item(t, b) {
                    Some(o.clone())
                } else if same_item(o, b) {
                    Some(t.clone())
                } else if same_item(t, b) {
                    Some(o.clone())
                } else if same_item(o, t) {
                    Some(o.clone())
                } else {
                    Some(merge_item_fields(Some(b), o, t, ctx)?)
                }
            }
            (None, None, None) => None,
            (None, Some(o), None) => Some(o.clone()),
            (None, None, Some(t)) => Some(t.clone()),
            (None, Some(o), Some(t)) => {
                if same_item(o, t) {
                    Some(o.clone())
                } else {
                    Some(merge_item_fields(None, o, t, ctx)?)
                }
            }
        };
        if let Some(item) = merged {
            merged_items.insert(id.clone(), item);
        }
    }

    // 改方胜：一侧整条目被删、另一侧修改并保留条目时，把保留方仍在且基线曾有的
    // 目录内资产一并保留，避免条目复活后原图/附件丢失。
    for (id, merged_item) in &merged_items {
        let _ = merged_item;
        let ours_has = ours.items.contains_key(id);
        let theirs_has = theirs.items.contains_key(id);
        if ours_has == theirs_has {
            continue;
        }
        let (source, source_item_path) = if ours_has {
            (ours, ours.items[id].path.as_str())
        } else {
            (theirs, theirs.items[id].path.as_str())
        };
        let Some(dir) = source_item_path.strip_suffix("/item.json") else {
            continue;
        };
        if dir.is_empty() {
            continue;
        }
        let prefix = format!("{dir}/");
        let Some(base_snapshot) = base else {
            continue;
        };
        for (path, entry) in &source.assets {
            if !path.starts_with(&prefix) || merged_assets.contains_key(path) {
                continue;
            }
            if base_snapshot.assets.contains_key(path) {
                merged_assets.insert(path.clone(), entry.clone());
            }
        }
    }

    // ---------------- 库元数据合并 ----------------
    let (merged_library, library_changed) =
        merge_library(base.map(|snapshot| &snapshot.library), &ours.library, &theirs.library)?;

    // ---------------- 墓碑合并 ----------------
    let mut tombstone_sources: Vec<&ItemTombstone> = Vec::new();
    for snapshot in [base, Some(ours), Some(theirs)].into_iter().flatten() {
        for tombstone in snapshot.tombstones.values() {
            tombstone_sources.push(tombstone);
        }
    }
    let mut merged_tombstones = canonicalize_tombstones(tombstone_sources.into_iter().cloned());

    if let Some(base) = base {
        for (id, base_item) in &base.items {
            if ours.items.contains_key(id) {
                continue;
            }
            // 本地已删条目：登记墓碑；若对端修改了它则改方胜并撤销墓碑。
            let theirs_item = theirs.items.get(id);
            let resurrected = theirs_item
                .is_some_and(|item| !item.deleted && !same_item(base_item, item));
            if resurrected {
                merged_tombstones.remove(id);
                continue;
            }
            let entry = merged_tombstones
                .entry(id.clone())
                .or_insert_with(|| ItemTombstone {
                    id: id.clone(),
                    purged_at_ms: ctx.now_ms,
                    device: ctx.ours_device.clone(),
                    seen_by: Vec::new(),
                    kind: Some(crate::sync::scope::item_category_from_json(&base_item.json)),
                });
            if entry.device.trim().is_empty() {
                entry.device = ctx.ours_device.clone();
            }
            if entry.purged_at_ms == 0 {
                entry.purged_at_ms = ctx.now_ms;
            }
        }
    }
    // 合并结果中存活的条目撤销同名墓碑。
    for (id, item) in &merged_items {
        if !item.deleted {
            merged_tombstones.remove(id);
        }
    }
    // seen_by 自动补入本机设备，并按保留期 + 活跃设备清理。
    let retention_ms = TOMBSTONE_RETENTION_DAYS as i64 * 86_400_000;
    for tombstone in merged_tombstones.values_mut() {
        if !tombstone
            .seen_by
            .iter()
            .any(|device| device == &ctx.ours_device)
        {
            tombstone.seen_by.push(ctx.ours_device.clone());
        }
        tombstone.seen_by.sort();
        tombstone.seen_by.dedup();
    }
    merged_tombstones.retain(|_, tombstone| {
        let expired = ctx.now_ms.saturating_sub(tombstone.purged_at_ms) >= retention_ms;
        let all_seen = ctx
            .active_devices
            .iter()
            .all(|device| tombstone.seen_by.contains(device));
        !(expired && all_seen)
    });
    let ours_tombstones_normalized = {
        let mut normalized = ours.tombstones.clone();
        for tombstone in normalized.values_mut() {
            tombstone.seen_by.sort();
            tombstone.seen_by.dedup();
        }
        normalized
    };
    let tombstones_changed = merged_tombstones != ours_tombstones_normalized;

    // ---------------- 正文内容字节与最终快照 ----------------
    let mut content_files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for source in [&ours.content_files, &theirs.content_files] {
        for (path, bytes) in source {
            if let Some(entry) = merged_assets.get(path) {
                if entry.sha == sha256_hex(bytes) && path.ends_with("/files/content.md") {
                    content_files
                        .entry(path.clone())
                        .or_insert_with(|| bytes.clone());
                }
            }
        }
    }
    for (path, bytes) in body_bytes {
        content_files.insert(path, bytes);
    }
    for kept in &kept_both {
        if kept.original_path.ends_with("/files/content.md") {
            if let Some(bytes) = theirs.content_files.get(&kept.original_path) {
                if sha256_hex(bytes) == kept.theirs_sha {
                    content_files.insert(kept.duplicate_path.clone(), bytes.clone());
                }
            }
        }
    }

    let mut snapshot = Snapshot {
        assets: merged_assets,
        items: merged_items,
        library: merged_library,
        tombstones: merged_tombstones,
        tree: crate::sync::protocol::Tree::new(Vec::new())?,
        tree_sha: String::new(),
        excluded_video_paths,
        excluded_item_ids: BTreeSet::new(),
        excluded_item_dirs: BTreeSet::new(),
        excluded_scope_paths: ours.excluded_scope_paths.clone(),
        content_files,
        skipped_oversize: ours.skipped_oversize.clone(),
    };
    snapshot.rebuild_tree()?;

    // ---------------- 相对 ours 的变更报告 ----------------
    let mut report = MergeReport {
        kept_both,
        body_merges,
        conflicts,
        library_changed,
        tombstones_changed,
        ..Default::default()
    };
    for (path, entry) in &snapshot.assets {
        match ours.assets.get(path) {
            None => report.added_assets.push(path.clone()),
            Some(existing) if !same_asset(existing, entry) => {
                report.updated_assets.push(path.clone())
            }
            _ => {}
        }
    }
    for path in ours.assets.keys() {
        if !snapshot.assets.contains_key(path) {
            report.deleted_assets.push(path.clone());
        }
    }
    for (id, item) in &snapshot.items {
        match ours.items.get(id) {
            None => report.added_items.push(id.clone()),
            Some(existing) if existing.json_sha != item.json_sha || existing.path != item.path => {
                report.updated_items.push(id.clone())
            }
            _ => {}
        }
    }
    for id in ours.items.keys() {
        if !snapshot.items.contains_key(id) {
            report.deleted_items.push(id.clone());
        }
    }
    delete_vs_modify.sort();
    delete_vs_modify.dedup();
    report.delete_vs_modify = delete_vs_modify;

    Ok(Merged { snapshot, report })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_blocks_round_trips_lf_crlf_and_no_trailing_newline() {
        for text in [
            "",
            "a",
            "a\n",
            "a\n\nb\n",
            "a\r\n\r\nb",
            "第一段。\n\n第二段。\n\n\n第三段",
            "\n\nleading\n\nmiddle\n",
            "a\nb\n\nc\n   \nd\n",
            "   \n\n  ",
        ] {
            let blocks = split_blocks(text);
            assert_eq!(blocks.concat(), text, "往返恒等失败：{text:?}");
        }
        assert_eq!(split_blocks("a\n\nb\n"), vec!["a\n\n", "b\n"]);
        assert_eq!(split_blocks("a\r\n\r\nb"), vec!["a\r\n\r\n", "b"]);
        assert!(split_blocks("").is_empty());
    }

    #[test]
    fn word_diff_cjk_ascii_and_mixed() {
        let theirs = "hello 世界 foo";
        assert!(word_diff("hello 世界 foo", theirs)
            .iter()
            .all(|seg| seg.kind == WordDiffKind::Same));

        let segs = word_diff("你好世界", "你好朋友");
        assert!(segs.iter().any(|s| s.kind == WordDiffKind::Same));
        assert!(segs
            .iter()
            .any(|s| s.kind == WordDiffKind::OursOnly && s.text.contains('世')));
        assert!(segs
            .iter()
            .any(|s| s.kind == WordDiffKind::TheirsOnly && s.text.contains('朋')));
        assert_eq!(
            segs.iter()
                .filter(|s| s.kind != WordDiffKind::TheirsOnly)
                .map(|s| s.text.as_str())
                .collect::<String>(),
            "你好世界"
        );
        assert_eq!(
            segs.iter()
                .filter(|s| s.kind != WordDiffKind::OursOnly)
                .map(|s| s.text.as_str())
                .collect::<String>(),
            "你好朋友"
        );

        let segs = word_diff("alpha beta", "alpha gamma");
        let ours_only: String = segs
            .iter()
            .filter(|s| s.kind == WordDiffKind::OursOnly)
            .map(|s| s.text.as_str())
            .collect();
        let theirs_only: String = segs
            .iter()
            .filter(|s| s.kind == WordDiffKind::TheirsOnly)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(ours_only, "beta");
        assert_eq!(theirs_only, "gamma");
    }

    #[test]
    fn duplicate_asset_naming_increments() {
        let mut occupied = BTreeSet::new();
        occupied.insert("dir/files/pic.png".to_string());
        let first = duplicate_path_for("dir/files/pic.png", &occupied);
        assert_eq!(first, "dir/files/pic (2).png");
        occupied.insert(first.clone());
        let second = duplicate_path_for("dir/files/pic.png", &occupied);
        assert_eq!(second, "dir/files/pic (3).png");
        assert_eq!(duplicate_path_for("no_ext", &BTreeSet::new()), "no_ext (2)");
    }

    #[test]
    fn body_merge_clean_overlap_and_true_conflict() {
        let ctx = MergeContext::new(1_000_000, "dev_a", "dev_b", vec![]);
        let base = "a\n\nb\n\nc\n";
        let ours = "a2\n\nb\n\nc\n";
        let theirs = "a\n\nb\n\nc2\n";
        let clean = merge_body_text(base, ours, theirs, 100, 1, 200, 1, &ctx);
        assert_eq!(clean.strategy, BodyMergeStrategy::Clean);
        assert_eq!(clean.merged_text, "a2\n\nb\n\nc2\n");
        assert_eq!(clean.ours_changed_blocks, 1);
        assert_eq!(clean.theirs_changed_blocks, 1);

        // 重叠且时间差 ≤ 5 分钟 → 后写胜，无冲突。
        let overlap_ours = "a-ours\n\nb\n\nc\n";
        let overlap_theirs = "a-theirs\n\nb\n\nc\n";
        let later = merge_body_text(
            base,
            overlap_ours,
            overlap_theirs,
            1_000_000,
            1,
            1_000_000 + 60_000,
            1,
            &ctx,
        );
        assert_eq!(later.strategy, BodyMergeStrategy::TheirsLaterWins);
        assert_eq!(later.merged_text, overlap_theirs);
        assert!(!later.block_conflicts.is_empty());

        // 双端各改 3 块、时间差 > 5 分钟 → 真冲突，主版本保留 ours。
        let base3 = "p1\n\np2\n\np3\n\np4\n";
        let ours3 = "o1\n\no2\n\no3\n\np4\n";
        let theirs3 = "t1\n\nt2\n\nt3\n\np4\n";
        let conflict = merge_body_text(
            base3,
            ours3,
            theirs3,
            1_000_000,
            3,
            1_000_000 + CONFLICT_OFFLINE_GAP_MS + 1,
            3,
            &ctx,
        );
        assert_eq!(conflict.strategy, BodyMergeStrategy::ConflictRecorded);
        assert_eq!(conflict.merged_text, ours3);
        assert!(conflict.ours_changed_blocks >= 3);
        assert!(conflict.theirs_changed_blocks >= 3);
        assert_eq!(conflict.block_conflicts.len(), 1);
    }
}
