//! Quiet 批注推送：新增 / 修改 / 删除、待推队列合并与汇总兜底。

use super::*;

/// 锚不上正文时的兜底汇总（追加到文末，不抢正文标题层级）。
fn quiet_summary_markdown(comments: &[QuietPendingComment]) -> String {
    let mut body = String::new();
    for comment in comments {
        let quote = crate::api::quiet_sanitize_annotation(&comment.quote);
        let quote = quote.split_whitespace().collect::<Vec<_>>().join(" ");
        let note = crate::api::quiet_sanitize_annotation(&comment.note);
        let note = note.split_whitespace().collect::<Vec<_>>().join(" ");
        if quote.is_empty() && note.is_empty() {
            continue;
        }
        if !quote.is_empty() {
            body.push_str(&format!(
                "> {}\n\n",
                crate::api::quiet_defuse_callout(&quote)
            ));
        }
        if !note.is_empty() {
            body.push_str(&format!("批注：{note}\n\n"));
        }
    }
    if body.is_empty() {
        return String::new();
    }
    format!("**批注汇总**\n\n{body}---\n")
}

pub(super) struct PushOutcome {
    pub(super) pushed: usize,
    pub(super) remaining: usize,
    pub(super) wrote: bool,
    pub(super) error: Option<String>,
}

/// 把一条新操作并入队列：同一高亮只留最后一条，已推送过的「新增」自动转「修改」。
fn merge_pending_op(queue: &mut Vec<QuietPendingComment>, doc: &QuietDoc, mut op: QuietPendingComment) {
    let hid = op.highlight_id.clone();
    if doc.excluded_note_ids.contains(&hid) {
        return;
    }
    if let Some(link) = doc.comment_ids.get(&hid) {
        if op.op == QuietNoteOp::Add {
            // 已经推送过：改成修改，防止重复评论。
            op.op = QuietNoteOp::Update;
            op.comment_id = link.comment_id.clone();
        }
    }
    queue.retain(|pending| pending.highlight_id != hid);
    if op.op == QuietNoteOp::Delete && doc.comment_ids.get(&hid).is_none() {
        // 从没推成功过：删掉本地待推新增即可，不需要任何 CLI 调用。
        return;
    }
    queue.push(op);
}

/// 用条目当前高亮校正队列：新增/修改带最新文字，删掉的高亮转删除操作。
fn normalize_queue_ops(
    mut queue: Vec<QuietPendingComment>,
    doc: &QuietDoc,
    highlights: &[crate::api::Highlight],
) -> Vec<QuietPendingComment> {
    for op in &mut queue {
        let current = highlights.iter().find(|hl| hl.id == op.highlight_id);
        match op.op {
            QuietNoteOp::Add => {
                if let Some(hl) = current {
                    op.quote = hl.quote.clone();
                    op.note = hl.note.clone();
                }
            }
            QuietNoteOp::Update => match current {
                Some(hl) if !hl.note.trim().is_empty() => {
                    if let Some(link) = doc.comment_ids.get(&op.highlight_id) {
                        // 文字没变：不打扰 Quiet（可能是别人在 Quiet 里改的）。
                        if link.note.trim() == hl.note.trim() {
                            op.op = QuietNoteOp::Delete;
                            op.comment_id.clear();
                            continue;
                        }
                        op.comment_id = link.comment_id.clone();
                    }
                    op.quote = hl.quote.clone();
                    op.note = hl.note.clone();
                }
                _ => {
                    op.op = QuietNoteOp::Delete;
                    op.comment_id = doc
                        .comment_ids
                        .get(&op.highlight_id)
                        .map(|link| link.comment_id.clone())
                        .unwrap_or_default();
                }
            },
            QuietNoteOp::Delete => {
                if op.comment_id.is_empty() {
                    op.comment_id = doc
                        .comment_ids
                        .get(&op.highlight_id)
                        .map(|link| link.comment_id.clone())
                        .unwrap_or_default();
                }
            }
        }
    }
    queue.retain(|op| match op.op {
        QuietNoteOp::Add => !op.note.trim().is_empty() && !op.quote.trim().is_empty(),
        QuietNoteOp::Update => !op.note.trim().is_empty() && !op.comment_id.is_empty(),
        QuietNoteOp::Delete => !op.comment_id.is_empty(),
    });
    // 同一高亮只保留最后一条操作（倒序去重后还原顺序）。
    let mut seen = std::collections::HashSet::new();
    let mut deduped: Vec<QuietPendingComment> = Vec::new();
    for op in queue.into_iter().rev() {
        if seen.insert(op.highlight_id.clone()) {
            deduped.push(op);
        }
    }
    deduped.reverse();
    deduped
}

/// 把待推批注逐条推到 Quiet：正文块内锚定 → 引用块整块批注 → 文末汇总兜底，绝不丢。
pub(super) fn push_pending_quiet_comments(
    backend: &SharedBackend,
    bin: &std::path::Path,
    id: &ItemId,
    doc: &QuietDoc,
    enqueue: Vec<QuietPendingComment>,
) -> PushOutcome {
    let _push_guard = QUIET_PUSH_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    // 抢到锁后重读最新队列与当前高亮：并发的另一笔推送可能已推完同一批。
    let fresh = backend.item(id).ok();
    let doc = fresh
        .as_ref()
        .and_then(|item| item.quiet_doc.clone())
        .unwrap_or_else(|| doc.clone());
    let highlights = fresh
        .as_ref()
        .map(|item| item.highlights.clone())
        .unwrap_or_default();
    let mut queue = doc.pending.clone();
    for op in enqueue {
        merge_pending_op(&mut queue, &doc, op);
    }
    let queue = normalize_queue_ops(queue, &doc, &highlights);
    if queue.is_empty() {
        let wrote = if doc.pending.is_empty() {
            false
        } else {
            // 队列里的操作在本地已失效（高亮被删/文字清空）：清盘，避免每次启动重试。
            backend
                .quiet_note_result(
                    id,
                    QuietNoteReport {
                        pending: Vec::new(),
                        ..Default::default()
                    },
                )
                .is_ok()
        };
        return PushOutcome {
            pushed: 0,
            remaining: 0,
            wrote,
            error: None,
        };
    }
    // 先落盘再调 CLI：进程中途退出也不丢待推操作。
    let persisted = backend
        .quiet_note_result(
            id,
            QuietNoteReport {
                pending: queue.clone(),
                ..Default::default()
            },
        )
        .is_ok();
    let (library, path) = quiet_doc_cli_args(&doc);
    let library = library.as_deref();
    let blocks = match quiet_cli::list_blocks(bin, &path, library) {
        Ok(blocks) => blocks,
        Err(e) => {
            return PushOutcome {
                pushed: 0,
                remaining: queue.len(),
                wrote: persisted,
                error: Some(format!("读取 Quiet 文档块失败：{e}")),
            };
        }
    };
    let mut remaining: Vec<QuietPendingComment> = Vec::new();
    let mut fallback: Vec<QuietPendingComment> = Vec::new();
    let mut synced: Vec<String> = Vec::new();
    let mut links: Vec<(String, QuietCommentSync)> = Vec::new();
    let mut forget: Vec<String> = Vec::new();
    let mut forget_synced: Vec<String> = Vec::new();
    let mut new_rev: Option<String> = None;
    let mut unsupported = false;
    let mut errors: Vec<String> = Vec::new();
    let mut pushed = 0usize;
    // 新增先推，再改，最后删；删除排在后面不会影响新增的锚定。
    let mut ordered = queue;
    ordered.sort_by_key(|op| match op.op {
        QuietNoteOp::Add => 0,
        QuietNoteOp::Update => 1,
        QuietNoteOp::Delete => 2,
    });
    for comment in ordered {
        match comment.op {
            QuietNoteOp::Add => {
                let quote = comment.quote.trim().to_string();
                let note = comment.note.trim().to_string();
                if quote.is_empty() || note.is_empty() {
                    continue;
                }
                if unsupported {
                    fallback.push(comment);
                    continue;
                }
                let mut candidates: Vec<&quiet_cli::QuietBlock> = blocks
                    .iter()
                    .filter(|block| !block.is_quote_root && block.text.contains(&quote))
                    .collect();
                candidates.sort_by_key(|block| block.text.chars().count());
                let Some(block) = candidates.first() else {
                    fallback.push(comment);
                    continue;
                };
                match quiet_cli::add_comment(
                    bin,
                    library,
                    &path,
                    &block.reference,
                    &note,
                    &quote,
                    1,
                    "Fullfold",
                ) {
                    Ok(added) => {
                        synced.push(comment.highlight_id.clone());
                        links.push((
                            comment.highlight_id.clone(),
                            QuietCommentSync {
                                comment_id: added.comment_id,
                                reply_id: added.reply_id,
                                note,
                            },
                        ));
                        pushed += 1;
                        if !added.rev.is_empty() {
                            new_rev = Some(added.rev);
                        }
                    }
                    Err(e) => {
                        if quiet_cli::quote_block_rejects_inline_quote(&e) {
                            match quiet_cli::add_block_comment(
                                bin,
                                library,
                                &path,
                                &block.reference,
                                &note,
                                "Fullfold",
                            ) {
                                Ok(added) => {
                                    synced.push(comment.highlight_id.clone());
                                    links.push((
                                        comment.highlight_id.clone(),
                                        QuietCommentSync {
                                            comment_id: added.comment_id,
                                            reply_id: added.reply_id,
                                            note,
                                        },
                                    ));
                                    pushed += 1;
                                    if !added.rev.is_empty() {
                                        new_rev = Some(added.rev);
                                    }
                                }
                                Err(e2) => {
                                    errors.push(format!("「{}」批注写入失败：{e2}", quote));
                                    fallback.push(comment);
                                }
                            }
                        } else if quiet_cli::comment_unsupported(&e) {
                            unsupported = true;
                            fallback.push(comment);
                        } else {
                            errors.push(format!("「{}」批注写入失败：{e}", quote));
                            remaining.push(comment);
                        }
                    }
                }
            }
            QuietNoteOp::Update => {
                if unsupported {
                    errors.push("当前 Quiet 版本不支持修改批注，请升级 Quiet".to_string());
                    remaining.push(comment);
                    continue;
                }
                let Some(link) = doc.comment_ids.get(&comment.highlight_id) else {
                    continue;
                };
                let mut reply_id = link.reply_id.clone();
                if reply_id.is_empty() {
                    match quiet_cli::list_comments(bin, library, &path) {
                        Ok(list) => {
                            reply_id = list
                                .iter()
                                .find(|c| c.id == comment.comment_id)
                                .and_then(|c| c.replies.first())
                                .map(|r| r.id.clone())
                                .unwrap_or_default();
                        }
                        Err(e) => {
                            errors.push(format!("读取 Quiet 批注线程失败：{e}"));
                            remaining.push(comment);
                            continue;
                        }
                    }
                }
                if reply_id.is_empty() {
                    errors.push("Quiet 批注线程缺少首条回复，无法修改".to_string());
                    remaining.push(comment);
                    continue;
                }
                let note = comment.note.trim().to_string();
                match quiet_cli::edit_comment(
                    bin,
                    library,
                    &path,
                    &comment.comment_id,
                    &reply_id,
                    &note,
                ) {
                    Ok(rev) => {
                        links.push((
                            comment.highlight_id.clone(),
                            QuietCommentSync {
                                comment_id: comment.comment_id.clone(),
                                reply_id,
                                note,
                            },
                        ));
                        pushed += 1;
                        if !rev.is_empty() {
                            new_rev = Some(rev);
                        }
                    }
                    Err(e) => {
                        errors.push(format!("修改 Quiet 批注失败：{e}"));
                        remaining.push(comment);
                    }
                }
            }
            QuietNoteOp::Delete => {
                if unsupported {
                    errors.push("当前 Quiet 版本不支持删除批注，请升级 Quiet".to_string());
                    remaining.push(comment);
                    continue;
                }
                match quiet_cli::delete_comment(bin, library, &path, &comment.comment_id) {
                    Ok(rev) => {
                        forget.push(comment.highlight_id.clone());
                        forget_synced.push(comment.highlight_id.clone());
                        pushed += 1;
                        if !rev.is_empty() {
                            new_rev = Some(rev);
                        }
                    }
                    Err(e) => {
                        errors.push(format!("删除 Quiet 批注失败：{e}"));
                        remaining.push(comment);
                    }
                }
            }
        }
    }
    if !fallback.is_empty() {
        let summary = quiet_summary_markdown(&fallback);
        if summary.trim().is_empty() {
            for comment in fallback {
                synced.push(comment.highlight_id);
                pushed += 1;
            }
        } else {
            match quiet_cli::insert_summary(bin, library, &path, None, &summary) {
                Ok(rev) => {
                    let count = fallback.len();
                    for comment in fallback {
                        synced.push(comment.highlight_id);
                    }
                    pushed += count;
                    if !rev.is_empty() {
                        new_rev = Some(rev);
                    }
                }
                Err(e) => {
                    errors.push(format!("批注汇总写入失败：{e}"));
                    remaining.extend(fallback);
                }
            }
        }
    }
    let remaining_count = remaining.len();
    let error = if errors.is_empty() {
        None
    } else {
        Some(errors.join("；"))
    };
    let wrote = backend
        .quiet_note_result(
            id,
            QuietNoteReport {
                synced_ids: synced,
                comment_links: links,
                forget_links: forget,
                forget_synced,
                pending: remaining,
                new_rev,
            },
        )
        .is_ok()
        || persisted;
    PushOutcome {
        pushed,
        remaining: remaining_count,
        wrote,
        error,
    }
}

/// 实时推送入口：先读最新条目（含待推队列），再推。
pub(in crate::bg) fn quiet_push_notes(
    backend: &SharedBackend,
    id: &ItemId,
    enqueue: Vec<QuietPendingComment>,
) -> (Option<Item>, usize, usize, Option<String>) {
    let Some(bin) = quiet_cli::find_quiet_bin() else {
        // CLI 不在：新批注也必须先落盘进待推队列，绝不因启动环境而丢。
        let pending = persist_enqueue(backend, id, &enqueue).unwrap_or(enqueue.len());
        return (None, 0, pending, Some("未找到 Quiet 连接组件".into()));
    };
    quiet_push_notes_with_bin(backend, &bin, id, enqueue)
}

/// 把新批注操作并入条目落盘的待推队列；返回合并后的队列长度。
fn persist_enqueue(
    backend: &SharedBackend,
    id: &ItemId,
    enqueue: &[QuietPendingComment],
) -> Option<usize> {
    let item = backend.item(id).ok()?;
    let doc = item.quiet_doc.clone()?;
    let mut queue = doc.pending.clone();
    for comment in enqueue {
        merge_pending_op(&mut queue, &doc, comment.clone());
    }
    let queue = normalize_queue_ops(queue, &doc, &item.highlights);
    backend
        .quiet_note_result(
            id,
            QuietNoteReport {
                pending: queue.clone(),
                ..Default::default()
            },
        )
        .ok()?;
    Some(queue.len())
}

#[doc(hidden)]
pub fn quiet_push_notes_with_bin(
    backend: &SharedBackend,
    bin: &std::path::Path,
    id: &ItemId,
    enqueue: Vec<QuietPendingComment>,
) -> (Option<Item>, usize, usize, Option<String>) {
    let Ok(item) = backend.item(id) else {
        return (None, 0, enqueue.len(), Some("条目读取失败".into()));
    };
    let Some(doc) = item.quiet_doc.clone() else {
        return (Some(item), 0, 0, None);
    };
    let outcome = push_pending_quiet_comments(backend, bin, id, &doc, enqueue);
    if let Some(error) = &outcome.error {
        crate::logging::line("WARN", &format!("quiet push failed id={id}: {error}"));
    }
    let refreshed = if outcome.wrote {
        backend.item(id).ok()
    } else {
        None
    };
    (refreshed, outcome.pushed, outcome.remaining, outcome.error)
}
