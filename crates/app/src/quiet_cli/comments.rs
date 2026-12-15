//! Quiet 批注相关命令：新增 / 修改 / 删除 / 列表与 JSON 解析。

use super::*;

#[allow(clippy::too_many_arguments)]
#[cfg(not(target_family = "wasm"))]
pub fn add_comment(
    bin: &Path,
    library: Option<&Path>,
    doc: &str,
    block_ref: &str,
    note: &str,
    quote: &str,
    occurrence: usize,
    author: &str,
) -> Result<QuietCommentAdded, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend([
        "comment".to_string(),
        format!("--quote={quote}"),
        "--occurrence".to_string(),
        occurrence.to_string(),
        format!("--author={author}"),
        // 不带 --json 时真 CLI 只打人类文本，rev 与批注 ID 都解析不到。
        "--json".to_string(),
        // `--` 之后一律按位置参数解析，防止前导 `-` 的正文或路径被当成选项报错。
        "--".to_string(),
        format!("{doc}#{}", block_ref.trim_start_matches('#')),
        note.to_string(),
    ]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_quiet(bin, &refs, None)?;
    let added = parse_comment_added(&out);
    if added.comment_id.trim().is_empty() {
        return Err(crate::i18n::t("Quiet 未返回批注 ID，同步状态异常").to_string());
    }
    Ok(added)
}

/// 在引用块根节点上挂整块批注（不带 `--quote` / `--occurrence`），返回提交结果。
///
/// Quiet 0.2.5 起，引用块根只能整块批注；带 `--quote` 会返回 `bad_args`。
#[cfg(not(target_family = "wasm"))]
pub fn add_block_comment(
    bin: &Path,
    library: Option<&Path>,
    doc: &str,
    block_ref: &str,
    note: &str,
    author: &str,
) -> Result<QuietCommentAdded, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend([
        "comment".to_string(),
        format!("--author={author}"),
        "--json".to_string(),
        "--".to_string(),
        format!("{doc}#{}", block_ref.trim_start_matches('#')),
        note.to_string(),
    ]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_quiet(bin, &refs, None)?;
    let added = parse_comment_added(&out);
    if added.comment_id.trim().is_empty() {
        return Err(crate::i18n::t("Quiet 未返回批注 ID，同步状态异常").to_string());
    }
    Ok(added)
}

/// 修改已推送批注的文字（`quiet comment edit DOC ID --reply RID TEXT`）。
#[cfg(not(target_family = "wasm"))]
pub fn edit_comment(
    bin: &Path,
    library: Option<&Path>,
    doc: &str,
    comment_id: &str,
    reply_id: &str,
    note: &str,
) -> Result<String, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend([
        "comment".to_string(),
        "edit".to_string(),
        "--reply".to_string(),
        reply_id.to_string(),
        "--json".to_string(),
        "--".to_string(),
        doc.to_string(),
        comment_id.to_string(),
        note.to_string(),
    ]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_quiet(bin, &refs, None).map(|out| parse_new_rev(&out))
}

/// 删除已推送的整条批注线程（`quiet comment delete DOC ID`）。
#[cfg(not(target_family = "wasm"))]
pub fn delete_comment(
    bin: &Path,
    library: Option<&Path>,
    doc: &str,
    comment_id: &str,
) -> Result<String, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend([
        "comment".to_string(),
        "delete".to_string(),
        "--json".to_string(),
        "--".to_string(),
        doc.to_string(),
        comment_id.to_string(),
    ]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_quiet(bin, &refs, None).map(|out| parse_new_rev(&out))
}

/// 新增批注的提交结果：新 rev、批注线程 ID、线程首条回复 ID。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuietCommentAdded {
    pub rev: String,
    pub comment_id: String,
    pub reply_id: String,
}

/// 从 `quiet comment --json` 输出解析提交 rev 与批注线程 / 首条回复 ID。
#[doc(hidden)]
pub fn parse_comment_added(out: &str) -> QuietCommentAdded {
    let mut added = QuietCommentAdded {
        rev: parse_new_rev(out),
        ..Default::default()
    };
    for value in parse_quiet_values(out) {
        if added.comment_id.is_empty() {
            if let Some(comment) = value.get("added") {
                added.comment_id = comment
                    .get("id")
                    .and_then(|id| id.as_str())
                    .unwrap_or("")
                    .to_string();
                added.reply_id = comment
                    .get("replies")
                    .and_then(|r| r.as_array())
                    .and_then(|list| list.first())
                    .and_then(|reply| reply.get("id"))
                    .and_then(|id| id.as_str())
                    .unwrap_or("")
                    .to_string();
            }
        }
        if added.comment_id.is_empty() {
            // `comment edit` 等命令把线程放在 `comment` 字段里。
            if let Some(comment) = value.get("comment") {
                added.comment_id = comment
                    .get("id")
                    .and_then(|id| id.as_str())
                    .unwrap_or("")
                    .to_string();
                added.reply_id = comment
                    .get("replies")
                    .and_then(|r| r.as_array())
                    .and_then(|list| list.first())
                    .and_then(|reply| reply.get("id"))
                    .and_then(|id| id.as_str())
                    .unwrap_or("")
                    .to_string();
            }
        }
    }
    added
}

/// 把兜底汇总插到元信息之后（`--before`）；没有锚点时放在文末，绝不抢正文标题。
/// 是否旧版 Quiet（没有 comment 命令）。
pub fn comment_unsupported(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("unknown command") || lower.contains("no command") || lower.contains(crate::i18n::t("不是有效"))
}

/// 一条 Quiet 批注回复。
#[derive(Debug, Clone, Default)]
pub struct QuietCommentReply {
    pub id: String,
    pub author: String,
    pub at: String,
    pub text: String,
}

/// 一条 Quiet 原生批注；版本快照按它渲染批注清单。
#[derive(Debug, Clone, Default)]
pub struct QuietComment {
    pub id: String,
    pub status: String,
    pub quote: String,
    pub author: String,
    pub at: String,
    pub replies: Vec<QuietCommentReply>,
}

/// `quiet comments DOC --status all --json`。
pub fn list_comments(
    bin: &Path,
    library: Option<&Path>,
    doc: &str,
) -> Result<Vec<QuietComment>, String> {
    let mut args: Vec<String> = Vec::new();
    if let Some(lib) = library {
        args.push("--library".to_string());
        args.push(lib.to_string_lossy().into_owned());
    }
    args.extend([
        "comments".to_string(),
        "--status".to_string(),
        "all".to_string(),
        "--json".to_string(),
        "--".to_string(),
        doc.to_string(),
    ]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_quiet(bin, &refs, None)?;
    let v = parse_quiet_json(&out).ok_or_else(|| crate::i18n::tf("解析 Quiet comments 失败：{out}", &[("out", format!("{}", out))]))?;
    let mut comments = Vec::new();
    let Some(list) = v.get("comments").and_then(|c| c.as_array()) else {
        return Ok(comments);
    };
    for item in list {
        let mut replies = Vec::new();
        if let Some(list) = item.get("replies").and_then(|r| r.as_array()) {
            for reply in list {
                replies.push(QuietCommentReply {
                    id: reply
                        .get("id")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                    author: reply
                        .get("author")
                        .and_then(|a| a.as_str())
                        .unwrap_or("")
                        .to_string(),
                    at: reply
                        .get("at")
                        .and_then(|a| a.as_str())
                        .unwrap_or("")
                        .to_string(),
                    text: reply
                        .get("text")
                        .and_then(|t| t.as_str())
                        .unwrap_or("")
                        .to_string(),
                });
            }
        }
        comments.push(QuietComment {
            id: item
                .get("id")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            status: item
                .get("status")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            quote: item
                .get("quote")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            author: item
                .get("author")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            at: item
                .get("at")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            replies,
        });
    }
    Ok(comments)
}

