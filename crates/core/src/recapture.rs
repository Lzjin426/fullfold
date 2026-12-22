//! 旧剪藏按需重新抓取：差异评估、批注/高亮保留与重锚、覆盖前受控备份。
//!
//! 本模块所有差异与批注评估均为纯函数（浏览器 wasm 演示也可编译），
//! 覆盖前备份仅在本地文件系统目标编译，单条最多保留最近 [`MAX_RECAPTURE_BACKUPS`] 份。

use crate::Highlight;

/// 单条旧剪藏覆盖前最多保留的备份份数（遵循衍生文件上限红线）。
pub const MAX_RECAPTURE_BACKUPS: usize = 3;

/// 重抓询问弹窗供用户选择的落盘方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecaptureChoice {
    /// 覆盖原剪藏（覆盖前自动备份旧正文与元数据，并尽量重锚高亮与批注）。
    Overwrite,
    /// 不动原剪藏与原批注，把本次重抓内容另存为一条新剪藏。
    CreateNew,
}

/// 单条高亮/批注在新正文中的保留评估结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HighlightRetention {
    /// 在新正文中精确找到原文（含语境消歧），可原位保留。
    Exact {
        /// 新正文中的起始 UTF-8 字节偏移。
        start: usize,
        /// 新正文中的结束 UTF-8 字节偏移。
        end: usize,
    },
    /// 原文仅因换行/空格等轻度排版调整而略有差异，已按空白归一化重锚回新正文。
    Normalized {
        /// 新正文中的起始 UTF-8 字节偏移。
        start: usize,
        /// 新正文中的结束 UTF-8 字节偏移。
        end: usize,
    },
    /// 原文已在新版本中被大幅改写或删除：无法挂回正文位置，但保留引文与批注文字不丢数据。
    Detached,
}

/// 单条高亮在重抓后的评估明细。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightRetentionEntry {
    /// 高亮 ID。
    pub highlight_id: String,
    /// 原引文摘录。
    pub quote: String,
    /// 是否附带用户批注。
    pub has_note: bool,
    /// 保留评估结果。
    pub status: HighlightRetention,
}

/// 整篇文章批注/高亮的保留汇总（供重抓询问弹窗直接向用户汇报）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HighlightRetentionSummary {
    /// 原文章高亮/批注总数。
    pub total: usize,
    /// 可精确原位保留的条数。
    pub exact_preserved: usize,
    /// 经轻度排版归一化后可原位保留的条数。
    pub normalized_preserved: usize,
    /// 因原文改写/删除需转为独立保留批注的条数（引文与批注内容不丢失）。
    pub detached: usize,
    /// 逐条评估明细。
    pub entries: Vec<HighlightRetentionEntry>,
}

impl HighlightRetentionSummary {
    /// 可继续挂在正文对应位置上的总条数。
    pub fn anchored_count(&self) -> usize {
        self.exact_preserved + self.normalized_preserved
    }

    /// 原有全部批注是否都能完整原位保留。
    pub fn all_anchored(&self) -> bool {
        self.detached == 0
    }
}

/// 参与重抓差异比对的文章快照摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecaptureSnapshot {
    /// 文章标题。
    pub title: String,
    /// 作者名。
    pub author: Option<String>,
    /// 发布时间。
    pub published_at: Option<String>,
    /// 是否已具备作者头像。
    pub has_author_avatar: bool,
    /// 正文 Markdown。
    pub markdown: String,
    /// 正文图片数量。
    pub image_count: usize,
    /// 附带视频数量。
    pub video_count: usize,
}

/// 重抓差异分析与批注保留评估报告。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecapturePreview {
    /// 正文内容是否有实质变动（忽略首尾空白与行尾 CRLF 差异）。
    pub content_changed: bool,
    /// 标题是否变化。
    pub title_changed: bool,
    /// 作者是否变化或新补齐。
    pub author_changed: bool,
    /// 发布时间是否变化或新补齐。
    pub published_at_changed: bool,
    /// 本次重抓是否新补齐了作者头像。
    pub avatar_added: bool,
    /// 旧正文字符数。
    pub old_chars: usize,
    /// 新正文字符数。
    pub new_chars: usize,
    /// 新增的非空行数（按行集合粗略统计，供用户快速感知变化量）。
    pub added_lines: usize,
    /// 删改的非空行数。
    pub removed_lines: usize,
    /// 旧图片数。
    pub old_images: usize,
    /// 新图片数。
    pub new_images: usize,
    /// 旧视频数。
    pub old_videos: usize,
    /// 新视频数。
    pub new_videos: usize,
    /// 高亮/批注保留评估汇总。
    pub highlights: HighlightRetentionSummary,
}

impl RecapturePreview {
    /// 是否有任何值得提示用户的变化（正文、元数据、头像、图视频数量任一变动）。
    pub fn has_any_changes(&self) -> bool {
        self.content_changed
            || self.title_changed
            || self.author_changed
            || self.published_at_changed
            || self.avatar_added
            || self.old_images != self.new_images
            || self.old_videos != self.new_videos
    }
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn clean_opt(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn non_empty_lines(text: &str) -> Vec<&str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect()
}

fn count_line_deltas(old_md: &str, new_md: &str) -> (usize, usize) {
    use std::collections::HashMap;
    let mut old_counts: HashMap<&str, usize> = HashMap::new();
    for line in non_empty_lines(old_md) {
        *old_counts.entry(line).or_insert(0) += 1;
    }
    let mut added = 0usize;
    for line in non_empty_lines(new_md) {
        if let Some(count) = old_counts.get_mut(line)
            && *count > 0
        {
            *count -= 1;
        } else {
            added += 1;
        }
    }
    let removed: usize = old_counts.values().sum();
    (added, removed)
}

fn normalize_markdown_for_diff(input: &str) -> String {
    let norm = normalize_newlines(input);
    let mut out = String::with_capacity(norm.len());
    let bytes = norm.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        // 把 Markdown 图片目标 `![alt](url)` 统一归一化为 `![alt](<img>)`，
        // 避免本地 `files/img_1.jpg` 与远程 `https://...` URL 差异把无变化文章误判为正文更新。
        if bytes[i] == b'!' && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
            if let Some(close_bracket) = norm[i + 2..].find("](") {
                let dest_start = i + 2 + close_bracket + 2;
                if let Some(close_paren) = norm[dest_start..].find(')') {
                    out.push_str(&norm[i..dest_start]);
                    out.push_str("<img>)");
                    i = dest_start + close_paren + 1;
                    continue;
                }
            }
        }
        let ch = norm[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    // 归一化视频块内的 `poster: ...` 行，避免本地封面路径与远程封面 URL 导致误判。
    out.lines()
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with("poster:") {
                "poster: <poster>"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 统计 Markdown 正文中的图片引用个数（用于重抓前后对称比对，避免受封面/快照图干扰）。
pub fn count_markdown_images(markdown: &str) -> usize {
    let bytes = markdown.as_bytes();
    let mut count = 0usize;
    let mut i = 0usize;
    while i + 3 < bytes.len() {
        if bytes[i] == b'!' && bytes[i + 1] == b'[' {
            if let Some(close_bracket) = markdown[i + 2..].find("](") {
                let dest_start = i + 2 + close_bracket + 2;
                if let Some(close_paren) = markdown[dest_start..].find(')') {
                    count += 1;
                    i = dest_start + close_paren + 1;
                    continue;
                }
            }
        }
        let ch = markdown[i..].chars().next().unwrap_or(' ');
        i += ch.len_utf8();
    }
    count
}

/// 分析旧文章与新抓内容的差异，并评估每条原有高亮/批注能否在新正文中原位保留。
pub fn analyze_recapture(
    old: &RecaptureSnapshot,
    new: &RecaptureSnapshot,
    highlights: &[Highlight],
) -> RecapturePreview {
    let old_norm = normalize_markdown_for_diff(&old.markdown);
    let new_norm = normalize_markdown_for_diff(&new.markdown);
    let content_changed = old_norm.trim() != new_norm.trim();
    let (added_lines, removed_lines) = if content_changed {
        count_line_deltas(&old_norm, &new_norm)
    } else {
        (0, 0)
    };
    let old_title = old.title.trim();
    let new_title = new.title.trim();
    let title_changed = !new_title.is_empty() && new_title != old_title;
    let author_changed =
        clean_opt(new.author.as_deref()).is_some() && clean_opt(new.author.as_deref()) != clean_opt(old.author.as_deref());
    let published_at_changed = clean_opt(new.published_at.as_deref()).is_some()
        && clean_opt(new.published_at.as_deref()) != clean_opt(old.published_at.as_deref());
    let avatar_added = !old.has_author_avatar && new.has_author_avatar;

    let highlights = evaluate_highlights(highlights, &new.markdown);
    RecapturePreview {
        content_changed,
        title_changed,
        author_changed,
        published_at_changed,
        avatar_added,
        old_chars: old_norm.trim().chars().count(),
        new_chars: new_norm.trim().chars().count(),
        added_lines,
        removed_lines,
        old_images: old.image_count,
        new_images: new.image_count,
        old_videos: old.video_count,
        new_videos: new.video_count,
        highlights,
    }
}

/// 评估全部高亮/批注在新正文中的保留情况（纯计算，不改动输入）。
pub fn evaluate_highlights(
    highlights: &[Highlight],
    new_markdown: &str,
) -> HighlightRetentionSummary {
    let mut summary = HighlightRetentionSummary {
        total: highlights.len(),
        ..Default::default()
    };
    let mut claimed: Vec<(usize, usize)> = Vec::new();
    for hl in highlights {
        let status = match_highlight_in_markdown(hl, new_markdown, &claimed);
        match status {
            HighlightRetention::Exact { start, end } => {
                claimed.push((start, end));
                summary.exact_preserved += 1;
            }
            HighlightRetention::Normalized { start, end } => {
                claimed.push((start, end));
                summary.normalized_preserved += 1;
            }
            HighlightRetention::Detached => summary.detached += 1,
        }
        summary.entries.push(HighlightRetentionEntry {
            highlight_id: hl.id.clone(),
            quote: hl.quote.clone(),
            has_note: !hl.note.trim().is_empty(),
            status,
        });
    }
    summary
}

/// 按新正文对已有高亮/批注列表执行重锚：
/// - 命中时更新 `start`/`end` 并刷新 `prefix`/`suffix`；
/// - 失锚时置 `start = 0, end = 0`，完整保留 `quote` 与 `note` 绝不丢弃。
pub fn reanchor_highlights(
    highlights: &[Highlight],
    new_markdown: &str,
) -> (Vec<Highlight>, HighlightRetentionSummary) {
    let summary = evaluate_highlights(highlights, new_markdown);
    let mut updated = Vec::with_capacity(highlights.len());
    for (hl, entry) in highlights.iter().zip(summary.entries.iter()) {
        let mut next = hl.clone();
        match entry.status {
            HighlightRetention::Exact { start, end }
            | HighlightRetention::Normalized { start, end } => {
                next.start = start;
                next.end = end;
                next.prefix = context_prefix(new_markdown, start, 32);
                next.suffix = context_suffix(new_markdown, end, 32);
            }
            HighlightRetention::Detached => {
                next.start = 0;
                next.end = 0;
            }
        }
        updated.push(next);
    }
    (updated, summary)
}

fn span_already_claimed(span: (usize, usize), claimed: &[(usize, usize)]) -> bool {
    claimed.contains(&span)
}

fn match_highlight_in_markdown(
    hl: &Highlight,
    markdown: &str,
    claimed: &[(usize, usize)],
) -> HighlightRetention {
    let quote = hl.quote.as_str();
    if quote.trim().is_empty() || markdown.is_empty() {
        return HighlightRetention::Detached;
    }

    // 第一层：精确子串匹配，跳过已被同文其它高亮占用的区间，并用语境打分与原偏移消歧。
    let exact_hits: Vec<(usize, usize)> = markdown
        .match_indices(quote)
        .map(|(start, slice)| (start, start + slice.len()))
        .filter(|&span| !span_already_claimed(span, claimed))
        .collect();
    if let Some((start, end)) = pick_best_candidate(markdown, &exact_hits, hl) {
        return HighlightRetention::Exact { start, end };
    }

    // 第二层：空白折叠归一化匹配（兼容普通换行改硬换行、连续空格、CRLF 等排版微调）。
    let (norm_md, byte_map) = collapse_whitespace_with_map(markdown);
    let (norm_quote, _) = collapse_whitespace_with_map(quote);
    if norm_quote.is_empty() {
        return HighlightRetention::Detached;
    }
    let mut norm_hits: Vec<(usize, usize)> = Vec::new();
    for (norm_start, slice) in norm_md.match_indices(&norm_quote) {
        let norm_end = norm_start + slice.len();
        if let (Some(&orig_start), Some(&orig_end)) =
            (byte_map.get(norm_start), byte_map.get(norm_end))
            && orig_start < orig_end
            && markdown.is_char_boundary(orig_start)
            && markdown.is_char_boundary(orig_end)
            && !span_already_claimed((orig_start, orig_end), claimed)
        {
            norm_hits.push((orig_start, orig_end));
        }
    }
    if let Some((start, end)) = pick_best_candidate(markdown, &norm_hits, hl) {
        return HighlightRetention::Normalized { start, end };
    }

    HighlightRetention::Detached
}

fn pick_best_candidate(
    markdown: &str,
    candidates: &[(usize, usize)],
    hl: &Highlight,
) -> Option<(usize, usize)> {
    if candidates.is_empty() {
        return None;
    }
    if candidates.len() == 1 {
        return Some(candidates[0]);
    }
    let want_prefix = collapse_whitespace_plain(&hl.prefix);
    let want_suffix = collapse_whitespace_plain(&hl.suffix);

    candidates
        .iter()
        .copied()
        .max_by(|&(a_start, a_end), &(b_start, b_end)| {
            let score_a = context_score(markdown, a_start, a_end, &want_prefix, &want_suffix);
            let score_b = context_score(markdown, b_start, b_end, &want_prefix, &want_suffix);
            score_a
                .cmp(&score_b)
                .then_with(|| {
                    let dist_a = a_start.abs_diff(hl.start);
                    let dist_b = b_start.abs_diff(hl.start);
                    dist_b.cmp(&dist_a)
                })
                .then_with(|| b_start.cmp(&a_start))
        })
}

fn context_score(
    markdown: &str,
    start: usize,
    end: usize,
    want_prefix: &str,
    want_suffix: &str,
) -> usize {
    let mut score = 0usize;
    if !want_prefix.is_empty() {
        let got = collapse_whitespace_plain(&context_prefix(markdown, start, 48));
        score += common_suffix_chars(&got, want_prefix);
    }
    if !want_suffix.is_empty() {
        let got = collapse_whitespace_plain(&context_suffix(markdown, end, 48));
        score += common_prefix_chars(&got, want_suffix);
    }
    score
}

fn common_prefix_chars(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}

fn common_suffix_chars(a: &str, b: &str) -> usize {
    a.chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(x, y)| x == y)
        .count()
}

fn context_prefix(text: &str, byte_pos: usize, max_chars: usize) -> String {
    let before = text.get(..byte_pos).unwrap_or("");
    let chars: Vec<char> = before.chars().collect();
    let keep = chars.len().saturating_sub(max_chars);
    chars[keep..].iter().collect()
}

fn context_suffix(text: &str, byte_pos: usize, max_chars: usize) -> String {
    let after = text.get(byte_pos..).unwrap_or("");
    after.chars().take(max_chars).collect()
}

fn collapse_whitespace_plain(text: &str) -> String {
    collapse_whitespace_with_map(text).0
}

/// 将任意连续空白折为单个空格并去掉首尾空白，同时返回 `norm` 每个字节位置
/// 对应的原文 UTF-8 字节偏移表（长度 `norm.len() + 1`）。
fn collapse_whitespace_with_map(text: &str) -> (String, Vec<usize>) {
    let mut norm = String::with_capacity(text.len());
    let mut map: Vec<usize> = Vec::with_capacity(text.len() + 1);
    let mut pending_space_start: Option<usize> = None;
    let mut last_non_ws_end = 0usize;
    let mut seen_non_ws = false;

    for (idx, ch) in text.char_indices() {
        let end = idx + ch.len_utf8();
        if ch.is_whitespace() {
            if seen_non_ws && pending_space_start.is_none() {
                pending_space_start = Some(idx);
            }
            continue;
        }
        if let Some(ws_start) = pending_space_start.take() {
            norm.push(' ');
            map.push(ws_start);
        }
        seen_non_ws = true;
        last_non_ws_end = end;
        let mut buf = [0u8; 4];
        let encoded = ch.encode_utf8(&mut buf);
        for _ in 0..encoded.len() {
            map.push(idx);
        }
        norm.push(ch);
    }
    map.push(last_non_ws_end);
    (norm, map)
}

/// 覆盖旧剪藏前把完整旧版本（`item.json` + 整套 `files/`）备份到条目目录下的
/// `.recapture-backup/<stamp>/`，并写入恢复记录 `record.json`。
///
/// 每次生成时间戳子目录并自动裁剪旧备份，最多保留最近 [`MAX_RECAPTURE_BACKUPS`] 份。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn backup_article_before_overwrite(
    item_dir: &std::path::Path,
) -> std::io::Result<std::path::PathBuf> {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    let backups_root = item_dir.join(".recapture-backup");
    fs::create_dir_all(&backups_root)?;

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut dir = backups_root.join(format!("{ts:020}"));
    let mut seq = 1u32;
    while dir.exists() {
        dir = backups_root.join(format!("{ts:020}-{seq:02}"));
        seq += 1;
    }
    fs::create_dir_all(&dir)?;

    let item_json = item_dir.join("item.json");
    if item_json.is_file() {
        fs::copy(&item_json, dir.join("item.json"))?;
    }
    let files = item_dir.join("files");
    if files.is_dir() {
        copy_tree_independent(&files, &dir.join("files"))?;
        let content_md = files.join("content.md");
        if content_md.is_file() {
            // 保持旧布局：根目录也留一份 content.md 便于恢复与既有测试读取。
            fs::copy(&content_md, dir.join("content.md"))?;
        }
    }
    let record = serde_json::json!({
        "format": 1,
        "created_at_ms": ts,
        "has_item_json": item_json.is_file(),
        "has_files": files.is_dir(),
    });
    let mut bytes = serde_json::to_vec_pretty(&record).map_err(std::io::Error::other)?;
    bytes.push(b'\n');
    let tmp = dir.join(".record.json.tmp");
    fs::write(&tmp, &bytes)?;
    fs::rename(&tmp, dir.join("record.json"))?;

    // 裁剪超出上限的旧备份，按字典序（即时间戳序）只保留最新 MAX_RECAPTURE_BACKUPS 份。
    let mut dirs: Vec<std::path::PathBuf> = fs::read_dir(&backups_root)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    while dirs.len() > MAX_RECAPTURE_BACKUPS {
        let oldest = dirs.remove(0);
        let _ = fs::remove_dir_all(oldest);
    }

    Ok(dir)
}

/// 备份用的独立拷贝：逐文件复制字节，不共享硬链接，避免改变原文件的链接计数或让后续写入影响备份。
#[cfg(not(target_family = "wasm"))]
fn copy_tree_independent(
    src: &std::path::Path,
    dst: &std::path::Path,
) -> std::io::Result<()> {
    use std::fs;
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree_independent(&from, &to)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn copy_tree(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    use std::fs;
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&from, &to)?;
        } else if fs::hard_link(&from, &to).is_err() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// 重抓提交/恢复统一使用的 `item.json` 身份哈希：按解析后的结构化条目重新序列化，
/// 与格式化空白和平台换行无关；提交前与恢复时用同一算法比较，绝不拿 payload 的
/// `item.sha256` 去比对本地化后的 `content.md`。
#[cfg(not(target_family = "wasm"))]
fn commit_item_json_sha256(item: &crate::model::ItemJson) -> crate::api::Result<String> {
    use sha2::{Digest, Sha256};
    let mut bytes = serde_json::to_vec_pretty(item)
        .map_err(|e| crate::api::CoreError::Corrupt(format!("条目 JSON 序列化失败：{e}")))?;
    bytes.push(b'\n');
    Ok(crate::util::hex_lower(&Sha256::digest(&bytes)))
}

#[cfg(not(target_family = "wasm"))]
fn commit_content_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    crate::util::hex_lower(&Sha256::digest(bytes))
}

/// 回滚已移动到 prev 的旧 files：先清掉新 files，再把 prev 改名回来。
/// 任一步失败都返回错误，由调用方保留 journal / prev 供下次打开继续恢复。
#[cfg(not(target_family = "wasm"))]
fn rollback_staged_files(prev: &std::path::Path, files: &std::path::Path) -> std::io::Result<()> {
    use std::fs;
    if files.exists() {
        fs::remove_dir_all(files)?;
    }
    fs::rename(prev, files)?;
    Ok(())
}

/// 重抓覆盖的提交日志：先落 journal 再切换目录与 `item.json`，崩溃后下次打开可恢复。
/// journal 记录待提交正文与条目 JSON 的内容哈希作为可信提交判据；只有回滚成功才删 journal。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn commit_staged_article(
    root: &std::path::Path,
    item_dir: &std::path::Path,
    stage_root: &std::path::Path,
    stamp: &str,
    item: &crate::model::ItemJson,
) -> crate::api::Result<()> {
    use std::fs;
    use crate::api::CoreError;

    let journal = crate::util::meta_dir(root).join("recapture.journal");
    let added_at = crate::util::rfc3339_to_ms(&item.added_at)
        .ok_or_else(|| CoreError::Corrupt(format!("条目 {} 的 added_at 无效", item.id)))?;
    let staged_content = fs::read(stage_root.join("files").join("content.md"))?;
    let files = item_dir.join("files");
    let journal_doc = serde_json::json!({
        "format": 2,
        "item_id": item.id,
        "added_at": added_at,
        "stamp": stamp,
        "content_sha256": commit_content_sha256(&staged_content),
        "item_sha256": commit_item_json_sha256(item)?,
        "had_old_files": files.exists(),
    });
    crate::util::atomic_write_json(&journal, &journal_doc)?;
    let prev = item_dir.join(format!(".recapture-prev-{stamp}"));
    let staged_files = stage_root.join("files");
    let moved_old = if files.exists() {
        fs::rename(&files, &prev)?;
        true
    } else {
        false
    };
    if let Err(error) = fs::rename(&staged_files, &files) {
        if moved_old {
            if rollback_staged_files(&prev, &files).is_err() {
                // 回滚失败：保留 journal 与 prev，绝不删除日志或清理旧版本。
                return Err(error.into());
            }
        }
        let _ = fs::remove_file(&journal);
        return Err(error.into());
    }
    if let Err(error) = crate::model::write_item_json(item_dir, item) {
        if moved_old {
            if rollback_staged_files(&prev, &files).is_err() {
                return Err(error);
            }
        } else if files.exists() && fs::remove_dir_all(&files).is_err() {
            return Err(error);
        }
        let _ = fs::remove_file(&journal);
        return Err(error);
    }
    // 提交已落盘：先清理上一版与暂存目录，最后才删除 journal（若删除失败，下次打开可凭哈希确认已提交）。
    if moved_old {
        let _ = fs::remove_dir_all(&prev);
    }
    let _ = fs::remove_dir_all(stage_root);
    let _ = fs::remove_file(&journal);
    Ok(())
}

/// 打开图库时恢复被中断的重抓覆盖：确认新版本完整才保留，否则回滚到完整上一版。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn recover_interrupted_recapture(root: &std::path::Path) -> crate::api::Result<bool> {
    use std::fs;
    use crate::api::CoreError;

    let journal = crate::util::meta_dir(root).join("recapture.journal");
    if !journal.is_file() {
        return Ok(false);
    }
    let raw = fs::read(&journal)?;
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&raw) else {
        let _ = fs::remove_file(&journal);
        return Ok(true);
    };
    let (Some(item_id), Some(added_at), Some(stamp)) = (
        value.get("item_id").and_then(|v| v.as_str()),
        value.get("added_at").and_then(|v| v.as_i64()),
        value.get("stamp").and_then(|v| v.as_str()),
    ) else {
        let _ = fs::remove_file(&journal);
        return Ok(true);
    };
    if item_id.is_empty()
        || !item_id.starts_with("cap_")
        || stamp.is_empty()
        || !stamp.chars().all(|c| c.is_ascii_alphanumeric())
    {
        let _ = fs::remove_file(&journal);
        return Ok(true);
    }
    let dir = crate::util::item_dir(root, added_at, item_id);
    let files = dir.join("files");
    let prev = dir.join(format!(".recapture-prev-{stamp}"));
    let stage = dir.join(format!(".recapture-stage-{stamp}"));
    let expected_content_sha = value
        .get("content_sha256")
        .and_then(|v| v.as_str())
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    let expected_item_sha = value
        .get("item_sha256")
        .and_then(|v| v.as_str())
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    let had_old_files = value.get("had_old_files").and_then(|v| v.as_bool());
    // 只有同时记录且匹配「正文内容哈希」与「条目 JSON 身份哈希」才判定新版本已提交；
    // 旧版 journal 缺判据时按未提交回滚（保守保留完整上一版），绝不拿 item.sha256 误比。
    let committed = expected_content_sha.zip(expected_item_sha).is_some_and(|(want_content, want_item)| {
        let item_ok = crate::model::read_item_json(&dir)
            .ok()
            .and_then(|item| commit_item_json_sha256(&item).ok())
            .is_some_and(|actual| actual == want_item);
        let content_ok = fs::read(files.join("content.md"))
            .map(|md| commit_content_sha256(&md) == want_content)
            .unwrap_or(false);
        item_ok && content_ok
    });
    let mut changed = false;
    if prev.is_dir() {
        if !files.exists() {
            // 旧 files 已移到 prev 且当前没有新 files：无条件恢复上一版。
            crate::util::move_dir(&prev, &files)?;
            changed = true;
        } else if !files.is_dir() {
            // files 被非目录占用：不能覆盖未知内容，保留 journal/prev/stage 供人工或重试恢复。
            return Err(CoreError::Io(std::io::Error::other(format!(
                "重抓恢复目标 files 路径不是目录：{item_id}"
            ))));
        } else if committed {
            let _ = fs::remove_dir_all(&prev);
        } else {
            // 回滚失败必须保留 journal / prev 供下次打开重试，且此时不得清理 stage 等现场。
            rollback_staged_files(&prev, &files).map_err(CoreError::Io)?;
            changed = true;
        }
    } else if committed == false
        && expected_content_sha.is_some()
        && had_old_files == Some(false)
        && files.exists()
    {
        // 首次提交（原本没有 files）在替换后失败：按 journal 判据回滚为无 files 状态。
        fs::remove_dir_all(&files)?;
        changed = true;
    }
    if stage.is_dir() {
        let _ = fs::remove_dir_all(&stage);
        changed = true;
    }
    let _ = fs::remove_file(&journal);
    if !dir.is_dir() {
        return Err(CoreError::Io(std::io::Error::other(format!(
            "重抓恢复目标目录不存在：{item_id}"
        ))));
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::HighlightStyle;

    fn mk_hl(id: &str, quote: &str, start: usize, prefix: &str, suffix: &str, note: &str) -> Highlight {
        Highlight {
            id: id.to_string(),
            start,
            end: start + quote.len(),
            quote: quote.to_string(),
            color: "yellow".to_string(),
            style: HighlightStyle::Highlight,
            note: note.to_string(),
            created_at: 1,
            prefix: prefix.to_string(),
            suffix: suffix.to_string(),
        }
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn rollback_staged_files_failure_preserves_prev_for_retry() {
        let tmp = tempfile::tempdir().unwrap();
        let prev = tmp.path().join("prev");
        std::fs::create_dir_all(&prev).unwrap();
        std::fs::write(prev.join("content.md"), b"old-content").unwrap();
        let files = tmp.path().join("files");
        std::fs::write(&files, b"blocker").unwrap();
        assert!(
            rollback_staged_files(&prev, &files).is_err(),
            "files 被非目录占用时回滚必须失败"
        );
        assert!(prev.join("content.md").is_file(), "回滚失败不得删除 prev");
        std::fs::remove_file(&files).unwrap();
        rollback_staged_files(&prev, &files).unwrap();
        assert_eq!(std::fs::read(files.join("content.md")).unwrap(), b"old-content");
        assert!(!prev.exists());
    }

    #[test]
    fn reanchor_preserves_exact_normalized_and_detaches_removed() {
        let old_md = "第一段介绍。\n重点句子在这里。\n第二段重复：重点句子在这里。\n即将删除的句子。";
        let new_md = "新增开头。\n\n第一段介绍。  \n重点句子在这里。\n第二段重复：重点句子在这里。\n尾注。";

        let hl_first = mk_hl(
            "hl_1",
            "重点句子在这里。",
            old_md.find("重点句子在这里。").unwrap(),
            "第一段介绍。\n",
            "\n第二段重复",
            "第一处批注",
        );
        let hl_second = mk_hl(
            "hl_2",
            "重点句子在这里。",
            old_md.rfind("重点句子在这里。").unwrap(),
            "第二段重复：",
            "\n即将删除",
            "第二处批注",
        );
        let hl_soft = mk_hl(
            "hl_3",
            "第一段介绍。\n重点句子在这里。",
            0,
            "",
            "",
            "跨硬换行批注",
        );
        let hl_gone = mk_hl(
            "hl_4",
            "即将删除的句子。",
            old_md.find("即将删除的句子。").unwrap(),
            "",
            "",
            "删掉后仍须留存的笔记",
        );

        let (updated, summary) = reanchor_highlights(&[hl_first, hl_second, hl_soft, hl_gone], new_md);
        assert_eq!(summary.total, 4);
        assert_eq!(summary.exact_preserved, 2);
        assert_eq!(summary.normalized_preserved, 1);
        assert_eq!(summary.detached, 1);
        assert_eq!(summary.anchored_count(), 3);
        assert!(!summary.all_anchored());

        assert_eq!(&new_md[updated[0].start..updated[0].end], "重点句子在这里。");
        assert_eq!(&new_md[updated[1].start..updated[1].end], "重点句子在这里。");
        assert!(updated[0].start < updated[1].start);
        assert_eq!(&new_md[updated[2].start..updated[2].end], "第一段介绍。  \n重点句子在这里。");
        assert_eq!(updated[3].start, 0);
        assert_eq!(updated[3].end, 0);
        assert_eq!(updated[3].quote, "即将删除的句子。");
        assert_eq!(updated[3].note, "删掉后仍须留存的笔记");
    }

    #[test]
    fn analyze_recapture_detects_no_content_change_with_avatar_added() {
        let old = RecaptureSnapshot {
            title: "旧标题".to_string(),
            author: Some("alice".to_string()),
            published_at: Some("2026-12-01".to_string()),
            has_author_avatar: false,
            markdown: "正文第一行\n正文第二行".to_string(),
            image_count: 2,
            video_count: 0,
        };
        let new = RecaptureSnapshot {
            has_author_avatar: true,
            markdown: "正文第一行\r\n正文第二行\n".to_string(),
            ..old.clone()
        };
        let preview = analyze_recapture(&old, &new, &[]);
        assert!(!preview.content_changed);
        assert!(preview.avatar_added);
        assert!(preview.has_any_changes());
        assert_eq!(preview.added_lines, 0);
        assert_eq!(preview.removed_lines, 0);
    }

    #[test]
    fn backup_keeps_only_latest_three_snapshots() {
        let root = std::env::temp_dir().join(format!(
            "fullfold-recapture-backup-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("files")).unwrap();
        std::fs::write(root.join("item.json"), b"{}").unwrap();
        std::fs::write(root.join("files/content.md"), b"hello").unwrap();

        for _ in 0..5 {
            backup_article_before_overwrite(&root).unwrap();
        }
        let entries: Vec<_> = std::fs::read_dir(root.join(".recapture-backup"))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), MAX_RECAPTURE_BACKUPS);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn analyze_recapture_ignores_localized_image_url_rewrite_and_dedups_claimed_spans() {
        let old = RecaptureSnapshot {
            title: "图集文章".to_string(),
            author: Some("alice".to_string()),
            published_at: None,
            has_author_avatar: true,
            markdown: "同一句话重复出现。\n\n![图一](files/img_1.png)\n\n同一句话重复出现。".to_string(),
            image_count: 1,
            video_count: 0,
        };
        let new = RecaptureSnapshot {
            markdown: "同一句话重复出现。\n\n![图一](https://cdn.example.com/img_1.png)\n\n同一句话重复出现。".to_string(),
            ..old.clone()
        };
        let hls = vec![
            Highlight {
                id: "hl_a".into(),
                start: 0,
                end: 27,
                quote: "同一句话重复出现。".into(),
                ..Default::default()
            },
            Highlight {
                id: "hl_b".into(),
                start: 56,
                end: 83,
                quote: "同一句话重复出现。".into(),
                ..Default::default()
            },
        ];
        let preview = analyze_recapture(&old, &new, &hls);
        assert!(!preview.content_changed, "本地路径与远程图片 URL 差异不应误判正文变化");
        assert_eq!(preview.highlights.exact_preserved, 2);
        let (reanchored, _) = reanchor_highlights(&hls, &new.markdown);
        assert_ne!(reanchored[0].start, reanchored[1].start, "同引文两条高亮必须分配不同区间");
    }
}
