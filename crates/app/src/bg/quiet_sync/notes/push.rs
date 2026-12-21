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
            body.push_str(&crate::i18n::tf("批注：{note}\n\n", &[("note", format!("{}", note))]));
        }
    }
    if body.is_empty() {
        return String::new();
    }
    crate::i18n::tf("**批注汇总**\n\n{body}---\n", &[("body", format!("{}", body))])
}

pub(super) struct PushOutcome {
    pub(super) pushed: usize,
    pub(super) remaining: usize,
    pub(super) wrote: bool,
    pub(super) error: Option<String>,
}

/// 把一条新操作并入队列：同一高亮只留最后一条，已推送过的「新增」自动转「修改」。
/// 当 `Delete` 已携带非空 `comment_id` 时，即使 `doc.comment_ids` 中已被移除也必须保留并执行删除。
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
        } else if op.op == QuietNoteOp::Delete && op.comment_id.is_empty() {
            op.comment_id = link.comment_id.clone();
        }
    }
    queue.retain(|pending| pending.highlight_id != hid);
    if op.op == QuietNoteOp::Delete
        && op.comment_id.is_empty()
        && doc.comment_ids.get(&hid).is_none()
    {
        // 既没有已知 comment_id 又从未推成功过：删掉本地待推新增即可，不需要任何 CLI 调用。
        return;
    }
    queue.push(op);
}

/// 用条目当前高亮校正队列：新增/修改带最新文字；本地高亮已不存在或文字已清空时
/// 只取消本地待推新增/修改，绝不把新增或修改推断成远端删除（删除只接受显式 Delete 意图）。
fn normalize_queue_ops(
    mut queue: Vec<QuietPendingComment>,
    doc: &QuietDoc,
    highlights: &[crate::api::Highlight],
) -> Vec<QuietPendingComment> {
    for op in &mut queue {
        let current = highlights.iter().find(|hl| hl.id == op.highlight_id);
        match op.op {
            QuietNoteOp::Add => match current {
                Some(hl) if !hl.note.trim().is_empty() => {
                    op.quote = hl.quote.clone();
                    op.note = hl.note.clone();
                }
                _ => {
                    // 高亮在推送前已被删除或批注已清空：放弃本地新增，绝不产生远端删除。
                    op.note.clear();
                }
            },
            QuietNoteOp::Update => match current {
                Some(hl) if !hl.note.trim().is_empty() => {
                    if let Some(link) = doc.comment_ids.get(&op.highlight_id) {
                        // 文字没变：不打扰 Quiet（可能是别人在 Quiet 里改的），取消本地待推修改。
                        if link.note.trim() == hl.note.trim() {
                            op.note.clear();
                            continue;
                        }
                        op.comment_id = link.comment_id.clone();
                    }
                    op.quote = hl.quote.clone();
                    op.note = hl.note.clone();
                }
                _ => {
                    // 本地状态已不存在或为空：只放弃本地待推修改，不把 Update 变成远端删除。
                    op.note.clear();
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
    // 读取失败、条目失去关联或文档身份已变化时必须停在本地，绝不带旧队列/空高亮去调用 CLI。
    let fresh = match backend.item(id) {
        Ok(item) => item,
        Err(e) => {
            return PushOutcome {
                pushed: 0,
                remaining: doc.pending.len() + enqueue.len(),
                wrote: false,
                error: Some(crate::i18n::tf(
                    "读取本地条目失败，已暂停 Quiet 批注同步：{}",
                    &[("0", format!("{}", err(e)))],
                )),
            };
        }
    };
    let Some(current_doc) = fresh.quiet_doc.clone() else {
        return PushOutcome {
            pushed: 0,
            remaining: enqueue.len(),
            wrote: false,
            error: Some(crate::i18n::t("条目未关联 Quiet 文档，已暂停批注推送").to_string()),
        };
    };
    if current_doc.library != doc.library
        || current_doc.library_path != doc.library_path
        || current_doc.path != doc.path
    {
        return PushOutcome {
            pushed: 0,
            remaining: current_doc.pending.len() + enqueue.len(),
            wrote: false,
            error: Some(crate::i18n::t("Quiet 文档身份已变化，已停止推送批注").to_string()),
        };
    }
    let doc = current_doc;
    let highlights = fresh.highlights.clone();
    let mut queue = doc.pending.clone();
    for op in enqueue {
        merge_pending_op(&mut queue, &doc, op);
    }
    let queue = normalize_queue_ops(queue, &doc, &highlights);
    if queue.is_empty() {
        let mut error = None;
        let wrote = if doc.pending.is_empty() {
            false
        } else {
            // 队列里的操作在本地已失效（高亮被删/文字清空）：清盘，避免每次启动重试。
            match backend.quiet_note_result(
                id,
                QuietNoteReport {
                    pending: Vec::new(),
                    ..Default::default()
                },
            ) {
                Ok(()) => true,
                Err(e) => {
                    error = Some(crate::i18n::tf("清理待推批注队列失败：{}", &[("0", format!("{}", err(e)))]));
                    false
                }
            }
        };
        return PushOutcome {
            pushed: 0,
            remaining: 0,
            wrote,
            error,
        };
    }
    let mut errors: Vec<String> = Vec::new();
    // 先落盘再调 CLI：进程中途退出也不丢待推操作；持久化失败也必须回传。
    let persisted = match backend.quiet_note_result(
        id,
        QuietNoteReport {
            pending: queue.clone(),
            ..Default::default()
        },
    ) {
        Ok(()) => true,
        Err(e) => {
            let message = crate::i18n::tf("暂存待推批注失败：{}", &[("0", format!("{}", err(e)))]);
            return PushOutcome {
                pushed: 0,
                remaining: queue.len(),
                wrote: false,
                error: Some(message),
            };
        }
    };
    let (library, path) = quiet_doc_cli_args(&doc);
    let library = library.as_deref();
    let blocks = match quiet_cli::list_blocks(bin, &path, library) {
        Ok(blocks) => blocks,
        Err(e) => {
            errors.push(crate::i18n::tf("读取 Quiet 文档块失败：{e}", &[("e", format!("{}", e))]));
            return PushOutcome {
                pushed: 0,
                remaining: queue.len(),
                wrote: persisted,
                error: Some(errors.join("；")),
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
    let mut pushed = 0usize;
    // 新增先推，再改，最后删；删除排在后面不会影响新增的锚定。
    let mut ordered = queue;
    ordered.sort_by_key(|op| match op.op {
        QuietNoteOp::Add => 0,
        QuietNoteOp::Update => 1,
        QuietNoteOp::Delete => 2,
    });
    // 有新增批注时用正文源码块偏移做精准段落 + 精确 occurrence 锚定。
    let has_add = ordered.iter().any(|op| op.op == QuietNoteOp::Add);
    let xml_blocks = if has_add {
        backend
            .export_quiet_docxml(id, false)
            .ok()
            .map(|exp| exp.blocks)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let xml_refs = if xml_blocks.is_empty() {
        Vec::new()
    } else {
        super::map_xml_blocks_to_cli_refs(&xml_blocks, &blocks)
    };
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
                let anchor = highlights
                    .iter()
                    .find(|hl| hl.id == comment.highlight_id)
                    .filter(|_| !xml_blocks.is_empty())
                    .map(|hl| super::resolve_xml_anchor(&xml_blocks, &xml_refs, hl, &quote));
                let (reference, occurrence) = match anchor {
                    Some(super::XmlAnchor::Found {
                        reference,
                        occurrence,
                    }) => (reference, occurrence),
                    Some(super::XmlAnchor::Uncommentable) => {
                        fallback.push(comment);
                        continue;
                    }
                    Some(super::XmlAnchor::NotFound) | None => {
                        let mut candidates: Vec<&quiet_cli::QuietBlock> = blocks
                            .iter()
                            .filter(|block| !block.is_quote_root && block.text.contains(&quote))
                            .collect();
                        candidates.sort_by_key(|block| block.text.chars().count());
                        let Some(block) = candidates.first() else {
                            fallback.push(comment);
                            continue;
                        };
                        (block.reference.clone(), 1)
                    }
                };
                let added = match quiet_cli::add_comment(
                    bin,
                    library,
                    &path,
                    &reference,
                    &note,
                    &quote,
                    occurrence,
                    "Fullfold",
                ) {
                    Ok(added) => added,
                    Err(e) if quiet_cli::quote_block_rejects_inline_quote(&e) => {
                        match quiet_cli::add_block_comment(
                            bin,
                            library,
                            &path,
                            &reference,
                            &note,
                            "Fullfold",
                        ) {
                            Ok(added) => added,
                            Err(e2) => {
                                errors.push(crate::i18n::tf("「{}」批注写入失败：{e2}", &[("0", format!("{}", quote)), ("e2", format!("{}", e2))]));
                                fallback.push(comment);
                                continue;
                            }
                        }
                    }
                    Err(e) if quiet_cli::comment_unsupported(&e) => {
                        unsupported = true;
                        fallback.push(comment);
                        continue;
                    }
                    Err(e) => {
                        errors.push(crate::i18n::tf("「{}」批注写入失败：{e}", &[("0", format!("{}", quote)), ("e", format!("{}", e))]));
                        remaining.push(comment);
                        continue;
                    }
                };
                if added.comment_id.trim().is_empty() {
                    errors.push(crate::i18n::tf("「{}」批注同步异常：Quiet 未返回批注 ID", &[("0", format!("{}", quote))]));
                    remaining.push(comment);
                    continue;
                }
                if !added.rev.is_empty() {
                    new_rev = Some(added.rev.clone());
                }
                // 在途新增即删防护：Add 完成后立刻核对磁盘最新 item.highlights，
                // 若高亮已被删除或批注已清空，紧跟删除刚创建的 Quiet 批注，绝不留孤儿。
                let still_active = backend
                    .item(id)
                    .ok()
                    .map(|latest| {
                        latest
                            .highlights
                            .iter()
                            .any(|hl| hl.id == comment.highlight_id && !hl.note.trim().is_empty())
                    })
                    .unwrap_or(true);
                if !still_active {
                    match quiet_cli::delete_comment(bin, library, &path, &added.comment_id) {
                        Ok(del_rev) => {
                            forget.push(comment.highlight_id.clone());
                            forget_synced.push(comment.highlight_id.clone());
                            if !del_rev.is_empty() {
                                new_rev = Some(del_rev);
                            }
                        }
                        Err(del_err) => {
                            errors.push(crate::i18n::tf("清理已删除批注失败：{del_err}", &[("del_err", format!("{}", del_err))]));
                            links.push((
                                comment.highlight_id.clone(),
                                QuietCommentSync {
                                    comment_id: added.comment_id.clone(),
                                    reply_id: added.reply_id,
                                    note,
                                },
                            ));
                            remaining.push(QuietPendingComment {
                                highlight_id: comment.highlight_id,
                                quote: comment.quote,
                                note: String::new(),
                                created_at: comment.created_at,
                                op: QuietNoteOp::Delete,
                                comment_id: added.comment_id,
                            });
                        }
                    }
                    continue;
                }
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
            }
            QuietNoteOp::Update => {
                if unsupported {
                    errors.push(crate::i18n::t("当前 Quiet 版本不支持修改批注，请升级 Quiet").to_string());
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
                            errors.push(crate::i18n::tf("读取 Quiet 批注线程失败：{e}", &[("e", format!("{}", e))]));
                            remaining.push(comment);
                            continue;
                        }
                    }
                }
                if reply_id.is_empty() {
                    errors.push(crate::i18n::t("Quiet 批注线程缺少首条回复，无法修改").to_string());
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
                        errors.push(crate::i18n::tf("修改 Quiet 批注失败：{e}", &[("e", format!("{}", e))]));
                        remaining.push(comment);
                    }
                }
            }
            QuietNoteOp::Delete => {
                if unsupported {
                    errors.push(crate::i18n::t("当前 Quiet 版本不支持删除批注，请升级 Quiet").to_string());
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
                        errors.push(crate::i18n::tf("删除 Quiet 批注失败：{e}", &[("e", format!("{}", e))]));
                        remaining.push(comment);
                    }
                }
            }
        }
    }
    if !fallback.is_empty() {
        // 兜底写入前也核对最新高亮，避免在途已删的高亮被写进汇总。
        if let Ok(latest) = backend.item(id) {
            fallback.retain(|comment| {
                latest
                    .highlights
                    .iter()
                    .any(|hl| hl.id == comment.highlight_id && !hl.note.trim().is_empty())
            });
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
                    errors.push(crate::i18n::tf("批注汇总写入失败：{e}", &[("e", format!("{}", e))]));
                    remaining.extend(fallback);
                }
            }
        }
    }
    let remaining_count = remaining.len();
    let wrote = match backend.quiet_note_result(
        id,
        QuietNoteReport {
            synced_ids: synced,
            comment_links: links,
            forget_links: forget,
            forget_synced,
            pending: remaining,
            new_rev,
        },
    ) {
        Ok(()) => true,
        Err(e) => {
            errors.push(crate::i18n::tf("保存 Quiet 批注状态失败：{}", &[("0", format!("{}", err(e)))]));
            persisted
        }
    };
    let error = if errors.is_empty() {
        None
    } else {
        Some(errors.join("；"))
    };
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
        return (None, 0, pending, Some(crate::i18n::t("未找到 Quiet 连接组件").into()));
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
        return (None, 0, enqueue.len(), Some(crate::i18n::t("条目读取失败").into()));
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn op(highlight_id: &str, op: QuietNoteOp, note: &str, comment_id: &str) -> QuietPendingComment {
        QuietPendingComment {
            highlight_id: highlight_id.into(),
            quote: "引文".into(),
            note: note.into(),
            created_at: 1,
            op,
            comment_id: comment_id.into(),
        }
    }

    fn highlight(id: &str, note: &str) -> crate::api::Highlight {
        crate::api::Highlight {
            id: id.into(),
            note: note.into(),
            quote: "引文".into(),
            ..Default::default()
        }
    }

    #[test]
    fn normalize_never_turns_add_or_update_into_remote_delete() {
        let mut doc = QuietDoc::default();
        doc.comment_ids.insert(
            "h-update".into(),
            crate::api::QuietCommentSync {
                comment_id: "c1".into(),
                reply_id: "r1".into(),
                note: "旧文字".into(),
            },
        );
        doc.comment_ids.insert(
            "h-delete".into(),
            crate::api::QuietCommentSync {
                comment_id: "c2".into(),
                reply_id: "r2".into(),
                note: "删除我".into(),
            },
        );
        let queue = vec![
            op("h-add", QuietNoteOp::Add, "本地新增", ""),
            op("h-update", QuietNoteOp::Update, "新文字", ""),
            op("h-delete", QuietNoteOp::Delete, "", ""),
        ];
        // 本地高亮全部读不到（例如临时读失败或结构变化）：Add/Update 只能被丢弃，绝不转成 Delete；
        // 显式 Delete 保留自身（不是由 Add/Update 变来）。
        let out = normalize_queue_ops(queue, &doc, &[]);
        assert!(
            out.iter().all(|op| op.op == QuietNoteOp::Delete),
            "缺高亮时不能把 Update/Add 转成 Delete: {out:?}"
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].highlight_id, "h-delete");

        // 高亮仍在、文字确实修改：Update 带最新文字与远端线程 ID，可用于 CLI 更新。
        let kept = normalize_queue_ops(
            vec![
                op("h-update", QuietNoteOp::Update, "新文字", ""),
                op("h-delete", QuietNoteOp::Delete, "", ""),
            ],
            &doc,
            &[highlight("h-update", "新文字"), highlight("h-delete", "删除我")],
        );
        assert_eq!(kept.len(), 2);
        let update = kept.iter().find(|op| op.highlight_id == "h-update").unwrap();
        assert_eq!(update.op, QuietNoteOp::Update);
        assert_eq!(update.comment_id, "c1");
        assert_eq!(update.note, "新文字");
        let delete = kept.iter().find(|op| op.highlight_id == "h-delete").unwrap();
        assert_eq!(delete.op, QuietNoteOp::Delete);
        assert_eq!(delete.comment_id, "c2");

        // 文字与服务端上次同步的一致：仅取消本地待推修改，不打扰 Quiet。
        let unchanged = normalize_queue_ops(
            vec![op("h-update", QuietNoteOp::Update, "旧文字", "")],
            &doc,
            &[highlight("h-update", "旧文字")],
        );
        assert!(unchanged.is_empty());
    }

    #[test]
    fn push_fails_closed_when_local_item_cannot_be_read() {
        let root = tempfile::tempdir().unwrap();
        let backend: SharedBackend = Arc::new(fullfold_core::Fullfold::open(root.path()).unwrap());
        let mut doc = QuietDoc::default();
        doc.library = "doc".into();
        doc.path = "doc/inbox/example.xml".into();
        doc.pending = vec![op("h1", QuietNoteOp::Update, "修改", "c1")];
        let out = push_pending_quiet_comments(
            &backend,
            std::path::Path::new("missing-quiet-cli"),
            &"cap_missing".to_string(),
            &doc,
            Vec::new(),
        );
        assert!(!out.wrote);
        assert_eq!(out.pushed, 0);
        assert_eq!(out.remaining, 1);
        let error = out.error.expect("读取失败必须回报错误");
        assert!(error.contains("读取本地条目失败"), "{error}");
    }
}
